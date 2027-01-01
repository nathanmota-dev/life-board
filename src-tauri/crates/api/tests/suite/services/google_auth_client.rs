use std::collections::HashMap;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use life_board_api::services::google_auth_client::{
    CodeGrant, GoogleAuthApi, GoogleAuthClient, GoogleAuthError, GoogleAuthResult, GoogleCredentials, GoogleLogin,
    GoogleTokens, GoogleUrls, authorization_url, new_flow_secrets,
};
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

use crate::common::google::{CLIENT_ID, CLIENT_SECRET, EMAIL, REDIRECT_URI, REFRESH_TOKEN, query_param};

fn credentials() -> GoogleCredentials {
    GoogleCredentials { client_id: CLIENT_ID.into(), client_secret: CLIENT_SECRET.into() }
}

async fn answering(route: &str, response: ResponseTemplate) -> (MockServer, GoogleAuthClient) {
    let server = MockServer::start().await;
    Mock::given(method("POST")).and(path(route)).respond_with(response).mount(&server).await;
    let client = GoogleAuthClient::with_urls(GoogleUrls::single(&server.uri()));
    (server, client)
}

fn token_answer(body: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(body)
}

fn error_answer(status: u16, error: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_json(json!({ "error": error, "error_description": "Synthetic" }))
}

/// The form fields of the only request `server` received.
async fn form(server: &MockServer) -> HashMap<String, String> {
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    let request: &Request = &requests[0];
    assert_eq!(request.headers.get("content-type").unwrap(), "application/x-www-form-urlencoded");
    oauth2::url::form_urlencoded::parse(&request.body).into_owned().collect()
}

fn fields(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())).collect()
}

fn claims() -> Value {
    json!({ "iss": "https://accounts.google.com", "aud": CLIENT_ID, "sub": "1", "email": EMAIL, "email_verified": true })
}

/// `claims` with `changes` on top; a `null` removes the claim.
fn claims_with(changes: Value) -> Value {
    let mut claims = claims();
    for (name, value) in changes.as_object().unwrap() {
        if value.is_null() {
            claims.as_object_mut().unwrap().remove(name);
        } else {
            claims[name] = value.clone();
        }
    }
    claims
}

fn id_token(claims: &Value) -> String {
    format!(
        "{}.{}.c2lnbmF0dXJl",
        URL_SAFE_NO_PAD.encode(r#"{"alg":"RS256"}"#),
        URL_SAFE_NO_PAD.encode(claims.to_string())
    )
}

/// Exchanges a code against a token endpoint that adds `extra` to its answer.
async fn exchange_with(extra: Value) -> GoogleAuthResult<GoogleLogin> {
    let mut answer = json!({ "access_token": "ya29.synthetic", "refresh_token": REFRESH_TOKEN, "expires_in": 3599, "token_type": "Bearer" });
    answer.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    let (_server, client) = answering("/token", token_answer(answer)).await;
    let grant = CodeGrant { code: "4/code", code_verifier: "verifier-123", redirect_uri: REDIRECT_URI };
    client.exchange_code(&credentials(), grant).await
}

#[tokio::test]
async fn reads_the_verified_email_from_the_id_token() {
    let accepted = [json!({}), json!({ "iss": "accounts.google.com" }), json!({ "email_verified": "true" })];
    for changes in accepted {
        let login = exchange_with(json!({ "id_token": id_token(&claims_with(changes.clone())) })).await;
        assert_eq!(login.unwrap().email, EMAIL, "{changes}");
    }
}

#[tokio::test]
async fn refuses_an_id_token_without_a_trusted_email() {
    let token = |changes: Value| json!({ "id_token": id_token(&claims_with(changes)) });
    let payload = URL_SAFE_NO_PAD.encode(claims().to_string());
    let cases = [
        (json!({}), "the ID token is missing"),
        (json!({ "id_token": "not-a-jwt" }), "the ID token is malformed"),
        (json!({ "id_token": "a.%%%.c" }), "the ID token is malformed"),
        (json!({ "id_token": format!("a.{}.c", URL_SAFE_NO_PAD.encode("not json")) }), "the ID token is malformed"),
        (json!({ "id_token": format!("a.{payload}.c.d") }), "the ID token is malformed"),
        (token(json!({ "iss": "https://accounts.example.com" })), "the ID token has another issuer"),
        (token(json!({ "iss": null })), "the ID token has another issuer"),
        (token(json!({ "aud": "other.apps.googleusercontent.com" })), "the ID token belongs to another client"),
        (token(json!({ "aud": null })), "the ID token belongs to another client"),
        (token(json!({ "email": null })), "the ID token has no email"),
        (token(json!({ "email": "" })), "the ID token has no email"),
        (token(json!({ "email_verified": false })), "the email is not verified"),
        (token(json!({ "email_verified": null })), "the email is not verified"),
    ];
    for (extra, reason) in cases {
        let error = exchange_with(extra.clone()).await.unwrap_err();
        assert_eq!(error, GoogleAuthError::NoEmail(reason), "{extra}");
        let printed = format!("{error} {error:?}");
        assert!(!printed.contains(EMAIL) && !printed.contains(&payload) && !printed.contains("ya29"), "{printed}");
    }
}

#[tokio::test]
async fn refuses_a_login_that_left_the_calendar_out() {
    let with_scope = |scope: &str| json!({ "scope": scope, "id_token": id_token(&claims()) });
    let denied = exchange_with(with_scope("openid https://www.googleapis.com/auth/userinfo.email")).await;
    assert_eq!(denied.unwrap_err(), GoogleAuthError::CalendarDenied);
    let granted =
        "https://www.googleapis.com/auth/calendar.events openid https://www.googleapis.com/auth/userinfo.email";
    assert_eq!(exchange_with(with_scope(granted)).await.unwrap().email, EMAIL);
}

#[tokio::test]
async fn exchanges_the_code_with_the_verifier_and_the_redirect_uri() {
    let answer = json!({ "access_token": "ya29.synthetic", "refresh_token": REFRESH_TOKEN, "expires_in": 3599, "token_type": "Bearer", "scope": "https://www.googleapis.com/auth/calendar.events", "id_token": id_token(&claims()) });
    let (server, client) = answering("/token", token_answer(answer)).await;
    let login = client
        .exchange_code(
            &credentials(),
            CodeGrant { code: "4/code", code_verifier: "verifier-123", redirect_uri: REDIRECT_URI },
        )
        .await
        .unwrap();

    assert_eq!(
        login,
        GoogleLogin {
            email: EMAIL.into(),
            tokens: GoogleTokens {
                access_token: "ya29.synthetic".into(),
                refresh_token: Some(REFRESH_TOKEN.into()),
                expires_in: Some(Duration::from_secs(3599)),
            },
        }
    );
    assert_eq!(
        form(&server).await,
        fields(&[
            ("grant_type", "authorization_code"),
            ("code", "4/code"),
            ("code_verifier", "verifier-123"),
            ("redirect_uri", REDIRECT_URI),
            ("client_id", CLIENT_ID),
            ("client_secret", CLIENT_SECRET),
        ])
    );
}

#[tokio::test]
async fn refreshes_with_the_refresh_token() {
    let answer = json!({ "access_token": "ya29.fresh", "expires_in": 3599, "token_type": "Bearer" });
    let (server, client) = answering("/token", token_answer(answer)).await;
    let tokens = client.refresh(&credentials(), REFRESH_TOKEN).await.unwrap();

    assert_eq!((tokens.access_token.as_str(), tokens.refresh_token), ("ya29.fresh", None));
    assert_eq!(
        form(&server).await,
        fields(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", REFRESH_TOKEN),
            ("client_id", CLIENT_ID),
            ("client_secret", CLIENT_SECRET),
        ])
    );
}

#[tokio::test]
async fn revokes_the_refresh_token() {
    let (server, client) = answering("/revoke", ResponseTemplate::new(200)).await;
    client.revoke(&credentials(), REFRESH_TOKEN).await.unwrap();

    assert_eq!(form(&server).await, fields(&[("token", REFRESH_TOKEN)]));

    let (_server, client) = answering("/revoke", error_answer(400, "invalid_token")).await;
    let error = client.revoke(&credentials(), REFRESH_TOKEN).await.unwrap_err();
    assert_eq!(error, GoogleAuthError::Google("Google refused the request (invalid_token).".into()));
    let (_server, client) = answering("/revoke", error_answer(400, "invalid_grant")).await;
    assert_eq!(client.revoke(&credentials(), REFRESH_TOKEN).await.unwrap_err(), GoogleAuthError::InvalidGrant);
    let (_server, client) = answering("/revoke", ResponseTemplate::new(503)).await;
    let error = client.revoke(&credentials(), REFRESH_TOKEN).await.unwrap_err();
    assert_eq!(error, GoogleAuthError::Google("Google answered 503.".into()));
    let unreachable = GoogleAuthClient::with_urls(GoogleUrls::single("http://127.0.0.1:9"));
    assert!(matches!(unreachable.revoke(&credentials(), REFRESH_TOKEN).await, Err(GoogleAuthError::Network(_))));
}

#[tokio::test]
async fn maps_token_endpoint_errors_without_echoing_the_body() {
    let (_server, client) = answering("/token", error_answer(400, "invalid_grant")).await;
    assert_eq!(client.refresh(&credentials(), REFRESH_TOKEN).await.unwrap_err(), GoogleAuthError::InvalidGrant);
    assert_eq!(
        client
            .exchange_code(
                &credentials(),
                CodeGrant { code: "code", code_verifier: "verifier", redirect_uri: REDIRECT_URI }
            )
            .await
            .unwrap_err(),
        GoogleAuthError::InvalidGrant
    );

    let (_server, client) = answering("/token", error_answer(401, "invalid_client")).await;
    assert_eq!(
        client.refresh(&credentials(), REFRESH_TOKEN).await.unwrap_err(),
        GoogleAuthError::InvalidClient("invalid_client".into())
    );

    let (_server, client) = answering("/token", error_answer(400, "invalid_request")).await;
    let error = client.refresh(&credentials(), REFRESH_TOKEN).await.unwrap_err();
    assert_eq!(error.to_string(), "Google refused the request (invalid_request).");

    let leaked = format!("{{\"access_token\": \"{REFRESH_TOKEN}\"");
    let (_server, client) =
        answering("/token", ResponseTemplate::new(200).set_body_raw(leaked, "application/json")).await;
    let error = client.refresh(&credentials(), REFRESH_TOKEN).await.unwrap_err();
    assert_eq!(error, GoogleAuthError::Google("Google sent an invalid response.".into()));

    let (_server, client) = answering("/token", ResponseTemplate::new(500)).await;
    let error = client.refresh(&credentials(), REFRESH_TOKEN).await.unwrap_err();
    assert!(
        matches!(&error, GoogleAuthError::Google(message) if message.starts_with("Google request failed")),
        "{error}"
    );
}

#[tokio::test]
async fn reports_network_failures() {
    let unreachable = GoogleAuthClient::with_urls(GoogleUrls::single("http://127.0.0.1:9"));
    let refresh = unreachable.refresh(&credentials(), REFRESH_TOKEN).await.unwrap_err();
    assert!(matches!(refresh, GoogleAuthError::Network(_)), "{refresh:?}");
    assert!(!refresh.to_string().contains(REFRESH_TOKEN));
}

#[tokio::test]
async fn builds_the_consent_url_on_the_configured_server() {
    let client = GoogleAuthClient::with_urls(GoogleUrls::single("http://127.0.0.1:9/"));
    assert_eq!(client.urls(), &GoogleUrls::single("http://127.0.0.1:9"));
    let verifier = "v".repeat(43);
    let url = authorization_url(client.accounts_url(), CLIENT_ID, REDIRECT_URI, "state-1", &verifier).unwrap();

    assert!(url.starts_with("http://127.0.0.1:9/o/oauth2/v2/auth?"), "{url}");
    assert_eq!(query_param(&url, "state").as_deref(), Some("state-1"));
    assert!(authorization_url(client.accounts_url(), CLIENT_ID, "not a url", "state", &verifier).is_err());
    assert!(authorization_url(client.accounts_url(), CLIENT_ID, REDIRECT_URI, "state", "short").is_err());
    assert!(authorization_url(client.accounts_url(), CLIENT_ID, REDIRECT_URI, "state", &"v".repeat(129)).is_err());
    let broken = GoogleAuthClient::with_urls(GoogleUrls::single("::"));
    assert!(authorization_url(broken.accounts_url(), CLIENT_ID, REDIRECT_URI, "s", &verifier).is_err());
    assert!(matches!(broken.refresh(&credentials(), REFRESH_TOKEN).await, Err(GoogleAuthError::Google(_))));
    let exchange = client
        .exchange_code(&credentials(), CodeGrant { code: "code", code_verifier: &verifier, redirect_uri: "not a url" })
        .await;
    assert!(matches!(exchange, Err(GoogleAuthError::Google(_))));
    assert_eq!(GoogleAuthClient::new().urls(), &GoogleUrls::default());
    assert_eq!(GoogleAuthClient::default().urls().accounts, "https://accounts.google.com");
}

#[test]
fn generates_fresh_flow_secrets_and_redacts_secrets_in_debug_output() {
    let (state, verifier) = new_flow_secrets();
    let (other_state, other_verifier) = new_flow_secrets();
    assert!(state.len() >= 16 && verifier.len() >= 43);
    assert!(state != other_state && verifier != other_verifier);

    let tokens = GoogleTokens {
        access_token: "ya29.secret".into(),
        refresh_token: Some(REFRESH_TOKEN.into()),
        expires_in: None,
    };
    let printed = format!("{tokens:?} {:?}", credentials());
    assert!(
        !printed.contains("ya29.secret") && !printed.contains(REFRESH_TOKEN) && !printed.contains(CLIENT_SECRET),
        "{printed}"
    );
}
