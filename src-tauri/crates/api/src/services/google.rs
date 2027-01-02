//! The Google account connection: OAuth 2.0 authorization code with PKCE, the
//! login in the user's default browser and the redirect back to this sidecar on
//! loopback. The OAuth client is built in (see [`GoogleCredentials::built_in`]); the
//! refresh token is sealed at rest; the pending flow and the access token live only
//! in memory.

mod store;
mod types;
pub use types::*;

use std::future::Future;
use std::sync::Arc;

use tokio::sync::Mutex;

use crate::clock;
use crate::db::Db;
use crate::db::columns::Timestamp;
use crate::db::schema::calendar::forget_google;
use crate::dto::google::PageLanguage;
use crate::error::{ApiError, ApiResult};
use crate::services::crypto::{CryptoService, SealedSecret};
use crate::services::google_auth_client::{
    CodeGrant, GoogleAuthApi, GoogleAuthError, GoogleCredentials, GoogleLogin, GoogleTokens, authorization_url,
    new_flow_secrets,
};

/// The clock the expiries follow; tests replace it.
pub type Now = Arc<dyn Fn() -> Timestamp + Send + Sync>;

struct BrowserFlow {
    state: String,
    code_verifier: String,
    redirect_uri: String,
    expires_at: Timestamp,
}

enum PendingFlow {
    Waiting(BrowserFlow),
    Exchanging(String),
}

struct CachedToken {
    token: String,
    expires_at: Timestamp,
}

#[derive(Clone)]
pub struct GoogleService {
    db: Db,
    client: Arc<dyn GoogleAuthApi>,
    /// `None` when the build has no OAuth client: Google Calendar is unavailable.
    credentials: Option<GoogleCredentials>,
    crypto: CryptoService,
    now: Now,
    pending: Arc<Mutex<Option<PendingFlow>>>,
    /// Also serializes refreshes, so concurrent callers share one.
    access: Arc<Mutex<Option<CachedToken>>>,
    /// Kept in memory: it only tells the user once, and resets with the app.
    conflict: Arc<std::sync::Mutex<Option<ConflictNotice>>>,
    /// The app's language at the last connect, for the page the browser shows at the end.
    page_language: Arc<std::sync::Mutex<Option<PageLanguage>>>,
}

impl GoogleService {
    pub fn new(
        db: Db,
        client: Arc<dyn GoogleAuthApi>,
        credentials: Option<GoogleCredentials>,
        crypto: CryptoService,
    ) -> Self {
        Self::with_clock(db, client, credentials, crypto, Arc::new(clock::now))
    }

    pub fn with_clock(
        db: Db,
        client: Arc<dyn GoogleAuthApi>,
        credentials: Option<GoogleCredentials>,
        crypto: CryptoService,
        now: Now,
    ) -> Self {
        Self {
            db,
            client,
            credentials,
            crypto,
            now,
            pending: Arc::new(Mutex::new(None)),
            access: Arc::new(Mutex::new(None)),
            conflict: Arc::default(),
            page_language: Arc::default(),
        }
    }

    fn now(&self) -> Timestamp {
        (self.now)()
    }

    pub async fn status(&self) -> ApiResult<GoogleStatus> {
        let pending = self.pending_flow_alive().await;
        let (pending_changes, last_conflict) = (store::pending_changes(&self.db).await?, self.last_conflict());
        let available = self.credentials.is_some();
        Ok(match store::find(&self.db).await? {
            Some(settings) => GoogleStatus {
                connected: settings.refresh_token.is_some(),
                reauth_required: settings.refresh_token.is_none() && settings.email.is_some(),
                email: settings.email,
                available,
                pending,
                last_sync_at: settings.last_sync_at,
                last_sync_error: settings.last_sync_error,
                pending_changes,
                last_conflict,
            },
            None => GoogleStatus {
                connected: false,
                email: None,
                available,
                pending,
                reauth_required: false,
                last_sync_at: None,
                last_sync_error: None,
                pending_changes,
                last_conflict,
            },
        })
    }

    /// Notes that Google's version of the event called `title` replaced a change made here.
    pub fn record_conflict(&self, title: &str, at: Timestamp) {
        *self.conflict.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
            Some(ConflictNotice { title: title.to_owned(), at });
    }

    fn last_conflict(&self) -> Option<ConflictNotice> {
        self.conflict.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    /// Only the wait for the browser uses the consent deadline.
    async fn pending_flow_alive(&self) -> bool {
        let mut pending = self.pending.lock().await;
        if matches!(pending.as_ref(), Some(PendingFlow::Waiting(flow)) if flow.expires_at <= self.now()) {
            *pending = None;
        }
        pending.is_some()
    }

    /// Starts a flow (replacing any pending one) and returns the consent page URL.
    /// `redirect_base` is the address this server listens on.
    pub async fn start_connect(&self, redirect_base: &str) -> ApiResult<GoogleConnectStart> {
        let client_id = self.require_credentials()?.client_id.clone();
        let (state, code_verifier) = new_flow_secrets();
        let redirect_uri = format!("{}{CALLBACK_PATH}", redirect_base.trim_end_matches('/'));
        let auth_url = authorization_url(self.client.accounts_url(), &client_id, &redirect_uri, &state, &code_verifier)
            .map_err(unavailable)?;
        let expires_at = self.now() + FLOW_TTL;
        *self.pending.lock().await =
            Some(PendingFlow::Waiting(BrowserFlow { state, code_verifier, redirect_uri, expires_at }));
        Ok(GoogleConnectStart { auth_url })
    }

    /// Remembers the app's language for the page of the next callback; `None` lets
    /// the browser's `Accept-Language` decide.
    pub fn set_page_language(&self, language: Option<PageLanguage>) {
        *self.page_language.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = language;
    }

    pub fn page_language(&self) -> Option<PageLanguage> {
        *self.page_language.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub async fn cancel_connect(&self) {
        *self.pending.lock().await = None;
    }

    /// Consumes the browser answer while leaving the exchange visible to status polls.
    fn take_flow(&self, pending: &mut Option<PendingFlow>, state: Option<&str>) -> ApiResult<BrowserFlow> {
        match pending.take() {
            Some(PendingFlow::Waiting(flow)) if state != Some(flow.state.as_str()) => {
                *pending = Some(PendingFlow::Waiting(flow));
                Err(ApiError::bad_request("invalid_state", "The answer doesn't match the pending connection."))
            }
            Some(PendingFlow::Waiting(flow)) if flow.expires_at <= self.now() => {
                Err(ApiError::bad_request("flow_expired", "The connection took too long. Start it again."))
            }
            Some(PendingFlow::Waiting(flow)) => {
                *pending = Some(PendingFlow::Exchanging(flow.state.clone()));
                Ok(flow)
            }
            other => {
                *pending = other;
                Err(no_pending_flow())
            }
        }
    }

    /// The browser came back with an error (consent denied): ends the flow it belongs to.
    pub async fn fail_connect(&self, state: Option<&str>) -> ApiResult<()> {
        let mut pending = self.pending.lock().await;
        self.take_flow(&mut pending, state)?;
        *pending = None;
        Ok(())
    }

    /// Checks the state and expiry, exchanges the code for the account's email and
    /// tokens, and seals the refresh token. Returns the email.
    pub async fn finish_connect(&self, code: &str, state: Option<&str>) -> ApiResult<String> {
        let flow = {
            let mut pending = self.pending.lock().await;
            self.take_flow(&mut pending, state)?
        };
        let (service, code) = (self.clone(), code.to_owned());
        // Finish or time out even if the browser closes the callback request.
        tokio::spawn(async move { service.complete_connect(&code, flow).await }).await.map_err(ApiError::internal)?
    }

    async fn complete_connect(&self, code: &str, flow: BrowserFlow) -> ApiResult<String> {
        let account = tokio::time::timeout(CONNECT_TIMEOUT, async {
            let account = self.exchange_account(code, &flow).await?;
            Ok((account, self.access.lock().await))
        })
        .await
        .unwrap_or_else(|_| Err(unavailable("The Google connection timed out. Connect again.")));

        // Check ownership and save under the same lock so cancel or a new login
        // can take effect while Google is answering, before the account is saved.
        let mut pending = self.pending.lock().await;
        if !matches!(pending.as_ref(), Some(PendingFlow::Exchanging(state)) if *state == flow.state) {
            return Err(no_pending_flow());
        }
        let result = match account {
            Ok(((email, sealed, token), mut cache)) => {
                store::save_account(&self.db, email.clone(), sealed, self.now()).await.map(|()| {
                    *cache = Some(token);
                    email
                })
            }
            Err(error) => Err(error),
        };
        *pending = None;
        result
    }

    async fn exchange_account(&self, code: &str, flow: &BrowserFlow) -> ApiResult<(String, SealedSecret, CachedToken)> {
        let credentials = self.require_credentials()?;
        let GoogleLogin { email, tokens } = self
            .client
            .exchange_code(
                credentials,
                CodeGrant { code, code_verifier: &flow.code_verifier, redirect_uri: &flow.redirect_uri },
            )
            .await
            .map_err(connect_error)?;
        let refresh_token = tokens
            .refresh_token
            .as_deref()
            .ok_or_else(|| unavailable("Google returned no refresh token. Connect again."))?;
        let sealed = self.crypto.seal(refresh_token).map_err(ApiError::internal)?;
        Ok((email, sealed, self.cached(&tokens)))
    }

    /// Revokes the refresh token (best effort), then forgets the account. The
    /// client credentials stay, so reconnecting is one click.
    pub async fn disconnect(&self) -> ApiResult<()> {
        self.cancel_connect().await;
        *self.access.lock().await = None;
        *self.conflict.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        let result = self.revoke_and_forget().await;
        // The imported events go with the account, even when forgetting it failed.
        let cleanup =
            self.db.call(|conn| conn.transaction().and_then(|tx| forget_google(&tx).and_then(|()| tx.commit())));
        cleanup.await?;
        result
    }

    async fn revoke_and_forget(&self) -> ApiResult<()> {
        let Some(settings) = store::find(&self.db).await? else { return Ok(()) };
        if let Some(sealed) = &settings.refresh_token {
            let revoked = match (self.require_credentials(), self.open(sealed)) {
                (Ok(credentials), Ok(token)) => {
                    self.client.revoke(credentials, &token).await.map_err(|e| e.to_string())
                }
                (Err(error), _) | (_, Err(error)) => Err(error.to_string()),
            };
            if let Err(error) = revoked {
                tracing::warn!("revoking the Google token failed: {error}");
            }
        }
        store::clear_refresh_token(&self.db, true, self.now()).await
    }

    /// A valid access token for the Calendar API: the cached one while it has more
    /// than a minute left, otherwise a refreshed one. `invalid_grant` drops the
    /// refresh token, so the status turns to `reauthRequired`.
    pub async fn access_token(&self) -> Result<String, GoogleTokenError> {
        let mut cache = self.access.lock().await;
        if let Some(cached) = cache.as_ref().filter(|cached| cached.expires_at - REFRESH_MARGIN > self.now()) {
            return Ok(cached.token.clone());
        }
        *cache = None;
        let settings = store::find(&self.db).await.map_err(google_failure)?.ok_or(GoogleTokenError::NotConnected)?;
        let Some(sealed) = &settings.refresh_token else {
            return Err(if settings.email.is_some() {
                GoogleTokenError::ReauthRequired
            } else {
                GoogleTokenError::NotConnected
            });
        };
        let credentials = self.require_credentials().map_err(google_failure)?;
        let refresh_token = self.open(sealed).map_err(google_failure)?;
        match self.client.refresh(credentials, &refresh_token).await {
            Ok(tokens) => {
                if let Some(rotated) = tokens.refresh_token.as_deref().filter(|token| *token != refresh_token) {
                    let sealed = self.crypto.seal(rotated).map_err(google_failure)?;
                    store::save_refresh_token(&self.db, sealed, self.now()).await.map_err(google_failure)?;
                }
                let cached = self.cached(&tokens);
                let token = cached.token.clone();
                *cache = Some(cached);
                Ok(token)
            }
            Err(GoogleAuthError::InvalidGrant) => {
                store::clear_refresh_token(&self.db, false, self.now()).await.map_err(google_failure)?;
                Err(GoogleTokenError::ReauthRequired)
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Runs `call` with an access token; after a `401` it refreshes the token once and retries.
    pub async fn with_access_token<T, F, Fut>(&self, call: F) -> Result<T, GoogleTokenError>
    where
        F: Fn(String) -> Fut,
        Fut: Future<Output = Result<T, GoogleAuthError>>,
    {
        let token = self.access_token().await?;
        match call(token.clone()).await {
            Err(GoogleAuthError::Unauthorized) => {
                self.expire_access_token(&token).await;
                Ok(call(self.access_token().await?).await?)
            }
            other => Ok(other?),
        }
    }

    /// The calendar the sync reads: the account's, once connected.
    pub async fn calendar_id(&self) -> Result<String, GoogleTokenError> {
        let settings = store::find(&self.db).await.map_err(google_failure)?.ok_or(GoogleTokenError::NotConnected)?;
        match (&settings.refresh_token, &settings.email) {
            (Some(_), _) => Ok(settings.calendar_id),
            (None, Some(_)) => Err(GoogleTokenError::ReauthRequired),
            (None, None) => Err(GoogleTokenError::NotConnected),
        }
    }

    /// Forgets `token` if it is still the cached one (another caller may have refreshed it).
    pub async fn expire_access_token(&self, token: &str) {
        let mut cache = self.access.lock().await;
        if cache.as_ref().is_some_and(|cached| cached.token == token) {
            *cache = None;
        }
    }

    fn cached(&self, tokens: &GoogleTokens) -> CachedToken {
        let lifetime = tokens
            .expires_in
            .and_then(|duration| chrono::TimeDelta::from_std(duration).ok())
            .unwrap_or(DEFAULT_TOKEN_LIFETIME);
        CachedToken { token: tokens.access_token.clone(), expires_at: self.now() + lifetime }
    }

    fn open(&self, sealed: &SealedSecret) -> ApiResult<String> {
        self.crypto.open(sealed).map_err(ApiError::internal)
    }

    fn require_credentials(&self) -> ApiResult<&GoogleCredentials> {
        self.credentials.as_ref().ok_or_else(|| {
            ApiError::bad_request("missing_credentials", "This build of Life Board has no Google OAuth client.")
        })
    }
}

fn no_pending_flow() -> ApiError {
    ApiError::bad_request("no_pending_flow", "No Google connection is waiting for an answer.")
}

fn google_failure(error: impl std::fmt::Display) -> GoogleTokenError {
    GoogleTokenError::Google(error.to_string())
}
