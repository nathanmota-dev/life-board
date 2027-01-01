//! Reads the account's email from the OpenID Connect ID token of a code exchange.
//!
//! The signature is not checked: the token comes straight from Google's token endpoint
//! over TLS, which OpenID Connect Core (section 3.1.3.7) accepts in its place. Never
//! use this for a token that came any other way.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{GoogleAuthError, GoogleAuthResult};

const ISSUERS: [&str; 2] = ["https://accounts.google.com", "accounts.google.com"];

/// What Google adds to a token endpoint answer when `openid` is granted.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct IdTokenField {
    pub id_token: Option<String>,
}

impl oauth2::ExtraTokenFields for IdTokenField {}

impl std::fmt::Debug for IdTokenField {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IdTokenField").field("id_token", &self.id_token.as_ref().map(|_| "<redacted>")).finish()
    }
}

#[derive(Deserialize)]
struct Claims {
    #[serde(default)]
    iss: String,
    #[serde(default)]
    aud: String,
    email: Option<String>,
    /// A boolean, though Google's documentation also shows it as a string.
    #[serde(default)]
    email_verified: Value,
}

fn claims(id_token: &str) -> Option<Claims> {
    let mut parts = id_token.split('.');
    let (Some(_header), Some(payload), Some(_signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).ok()?).ok()
}

/// The verified email in `id_token`, issued by Google to `client_id`.
pub(super) fn verified_email(id_token: Option<&str>, client_id: &str) -> GoogleAuthResult<String> {
    let refused = |reason| Err(GoogleAuthError::NoEmail(reason));
    let Some(id_token) = id_token else { return refused("the ID token is missing") };
    let Some(claims) = claims(id_token) else { return refused("the ID token is malformed") };
    if !ISSUERS.contains(&claims.iss.as_str()) {
        return refused("the ID token has another issuer");
    }
    if claims.aud != client_id {
        return refused("the ID token belongs to another client");
    }
    let Some(email) = claims.email.filter(|email| !email.is_empty()) else {
        return refused("the ID token has no email");
    };
    if claims.email_verified != Value::Bool(true) && claims.email_verified != "true" {
        return refused("the email is not verified");
    }
    Ok(email)
}
