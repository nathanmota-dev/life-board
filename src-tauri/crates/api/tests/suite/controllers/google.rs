use std::sync::Arc;

use axum::body::Body;
use axum::http::request::Parts;
use axum::http::{Request, StatusCode};
use axum::response::{IntoResponse, Response};
use life_board_api::plugins::auth::Authenticator;
use serde_json::json;

use crate::common::google::{CLIENT_SECRET, EMAIL, FakeCalendar, FakeGoogle, REFRESH_TOKEN, SERVER_URL, state_of};
use crate::common::{TestApp, TestResponse, assert_match};

async fn app(fake: &Arc<FakeGoogle>) -> TestApp {
    let client = fake.clone();
    TestApp::with(|options| {
        options.google_client = Some(client);
        options.server_url = Some(SERVER_URL.into());
    })
    .await
}

/// `POST /google/connect`, returning the flow's `state`.
async fn start(ctx: &TestApp) -> String {
    start_at(ctx, "/api/google/connect").await
}

async fn start_at(ctx: &TestApp, uri: &str) -> String {
    let started = ctx.post_empty(uri).await;
    assert_eq!(started.status(), 200, "{}", started.text());
    state_of(started.json()["authUrl"].as_str().unwrap())
}

#[track_caller]
fn assert_page(response: &TestResponse, status: u16, text: &str) {
    assert_eq!(response.status(), status, "{}", response.text());
    assert_eq!(response.header("content-type"), Some("text/html; charset=utf-8"));
    assert_eq!(response.header("cache-control"), Some("no-store"));
    assert!(response.text().contains(text), "{}", response.text());
}

#[tokio::test]
async fn reports_the_status_without_any_secret() {
    let fake = FakeGoogle::new();
    let ctx = app(&fake).await;
    let empty = ctx.get("/api/google/status").await;
    assert_eq!(empty.status(), 200);
    assert_eq!(
        empty.json(),
        json!({ "connected": false, "email": null, "available": true, "pending": false, "reauthRequired": false, "lastSyncAt": null, "lastSyncError": null, "pendingChanges": 0, "lastConflict": null })
    );
    assert!(!empty.text().contains(CLIENT_SECRET));
}

#[tokio::test]
async fn no_longer_takes_credentials_from_the_user() {
    let ctx = app(&FakeGoogle::new()).await;
    let saved = ctx.put("/api/google/credentials", json!({ "clientId": "x", "clientSecret": "y" })).await;
    assert_eq!(saved.status(), 404, "{}", saved.text());
}

#[tokio::test]
async fn connects_through_the_callback_and_disconnects() {
    let fake = FakeGoogle::new();
    let ctx = app(&fake).await;
    let state = start(&ctx).await;
    assert_eq!(ctx.get("/api/google/status").await.json()["pending"], true);

    let page = ctx.get(&format!("/api/google/oauth/callback?code=4%2Fcode&state={state}&scope=x")).await;
    assert_page(&page, 200, "Google Calendar connected");
    assert!(page.text().contains("You can close this tab and go back to Life Board."));
    assert!(page.text().contains("<html lang=\"en\">"));
    assert!(!page.text().contains("Você"), "{}", page.text());
    let status = ctx.get("/api/google/status").await.json();
    assert_match(&status, &json!({ "connected": true, "email": EMAIL, "pending": false }));
    assert!(!status.to_string().contains(REFRESH_TOKEN));

    let late = ctx.get(&format!("/api/google/oauth/callback?code=again&state={state}")).await;
    assert_page(&late, 400, "no_pending_flow");

    assert_error_code(&ctx.delete("/api/google/disconnect").await, 200, None);
    assert_eq!(fake.count("revoke("), 1);
    assert_match(
        &ctx.get("/api/google/status").await.json(),
        &json!({ "connected": false, "available": true, "email": null }),
    );
}

#[track_caller]
fn assert_error_code(response: &TestResponse, status: u16, code: Option<&str>) {
    assert_eq!(response.status(), status, "{}", response.text());
    match code {
        Some(code) => assert_eq!(response.json()["error"], code),
        None => assert!(response.json().get("error").is_none(), "{}", response.text()),
    }
}

#[tokio::test]
async fn answers_error_pages_for_denied_forged_and_incomplete_callbacks() {
    let fake = FakeGoogle::new();
    let ctx = app(&fake).await;
    let state = start(&ctx).await;

    let forged = ctx.get("/api/google/oauth/callback?code=x&state=forged").await;
    assert_page(&forged, 400, "invalid_state");
    let missing = ctx.get("/api/google/oauth/callback").await;
    assert_page(&missing, 400, "missing_code");
    assert!(missing.text().contains("connect Google Calendar"));
    assert!(!missing.text().contains("Não foi possível"), "{}", missing.text());
    assert_eq!(ctx.get("/api/google/status").await.json()["pending"], true);

    let injected = ctx.get("/api/google/oauth/callback?error=%3Cscript%3Ealert(1)%3C%2Fscript%3E&state=forged").await;
    assert_page(&injected, 400, "scriptalert1script");
    assert!(!injected.text().contains("<script>"));
    assert_eq!(ctx.get("/api/google/status").await.json()["pending"], true);

    let denied = ctx.get(&format!("/api/google/oauth/callback?error=access_denied&state={state}")).await;
    assert_page(&denied, 400, "access_denied");
    assert_eq!(ctx.get("/api/google/status").await.json()["pending"], false);
    assert_page(&ctx.get("/api/google/oauth/callback?error=%3C%3E").await, 400, "unknown_error");
    assert_eq!(fake.count("exchange_code("), 0);
}

#[tokio::test]
async fn cancels_a_pending_connection() {
    let ctx = app(&FakeGoogle::new()).await;
    let state = start(&ctx).await;

    assert_error_code(&ctx.delete("/api/google/connect").await, 200, None);
    assert_eq!(ctx.get("/api/google/status").await.json()["pending"], false);
    assert_page(&ctx.get(&format!("/api/google/oauth/callback?code=x&state={state}")).await, 400, "no_pending_flow");
}

#[tokio::test]
async fn needs_a_built_in_client_and_the_server_address_to_connect() {
    let fake = FakeGoogle::new();
    let client = fake.clone();
    let without_client = TestApp::with(|options| {
        options.google_client = Some(client);
        options.google_credentials = None;
        options.server_url = Some(SERVER_URL.into());
    })
    .await;
    assert_eq!(without_client.get("/api/google/status").await.json()["available"], false);
    assert_error_code(&without_client.post_empty("/api/google/connect").await, 400, Some("missing_credentials"));

    let client = fake.clone();
    let without_address = TestApp::with(|options| options.google_client = Some(client)).await;
    assert_error_code(&without_address.post_empty("/api/google/connect").await, 500, Some("internal_error"));
}

#[tokio::test]
async fn shows_exchange_failures_on_the_page() {
    let fake = FakeGoogle::new();
    fake.on_exchange(|_| Err(life_board_api::services::google_auth_client::GoogleAuthError::Network("down".into())));
    let ctx = app(&fake).await;
    let state = start(&ctx).await;

    assert_page(&ctx.get(&format!("/api/google/oauth/callback?code=x&state={state}")).await, 502, "google_unavailable");
    assert_eq!(ctx.get("/api/google/status").await.json()["connected"], false);
}

#[tokio::test]
async fn explains_on_the_page_a_login_without_an_email_or_without_the_calendar() {
    use life_board_api::services::google_auth_client::GoogleAuthError;
    let fake = FakeGoogle::new();
    let ctx = app(&fake).await;
    let cases = [
        (
            GoogleAuthError::NoEmail("the email is not verified"),
            502,
            "google_email_unavailable",
            "não confirmou o e-mail",
        ),
        (GoogleAuthError::CalendarDenied, 400, "access_denied", "precisa da permissão"),
    ];
    for (error, status, code, hint) in cases {
        fake.on_exchange(move |_| Err(error.clone()));
        let state = start_at(&ctx, "/api/google/connect?language=pt").await;
        let page = ctx.get(&format!("/api/google/oauth/callback?code=x&state={state}")).await;
        assert_page(&page, status, code);
        assert_page(&page, status, hint);
        assert!(!page.text().contains("{hint}"));
        assert_match(&ctx.get("/api/google/status").await.json(), &json!({ "connected": false, "pending": false }));
    }
}

#[tokio::test]
async fn answers_the_page_in_the_app_language_or_else_the_browser_language() {
    let fake = FakeGoogle::new();
    let ctx = app(&fake).await;

    let state = start_at(&ctx, "/api/google/connect?language=pt").await;
    let page = ctx.get(&format!("/api/google/oauth/callback?code=x&state={state}")).await;
    assert_page(&page, 200, "Google Agenda conectado");
    assert!(page.text().contains("Você já pode fechar esta aba e voltar ao Life Board."));
    assert!(page.text().contains("<html lang=\"pt-BR\">"));
    assert!(!page.text().contains("connected"), "{}", page.text());

    // Without a language from the app, the browser's Accept-Language decides.
    assert_error_code(&ctx.delete("/api/google/disconnect").await, 200, None);
    let state = start(&ctx).await;
    let request = Request::get(format!("/api/google/oauth/callback?error=access_denied&state={state}"))
        .header("accept-language", "fr-FR,pt-BR;q=0.9,en;q=0.8")
        .body(Body::empty())
        .unwrap();
    let denied = ctx.send(request).await;
    assert_page(&denied, 400, "Não foi possível conectar o Google Agenda");
    assert_page(&denied, 400, "precisa da permissão");

    let state = start_at(&ctx, "/api/google/connect?language=en").await;
    let request = Request::get(format!("/api/google/oauth/callback?error=access_denied&state={state}"))
        .header("accept-language", "pt-BR")
        .body(Body::empty())
        .unwrap();
    let denied = ctx.send(request).await;
    assert_page(&denied, 400, "connect Google Calendar");
    assert_page(&denied, 400, "needs the permission");
}

#[tokio::test]
async fn refuses_an_unknown_page_language() {
    let ctx = app(&FakeGoogle::new()).await;
    assert_error_code(&ctx.post_empty("/api/google/connect?language=fr").await, 400, Some("validation_error"));
    assert_eq!(ctx.get("/api/google/status").await.json()["pending"], false);
}

struct RejectAll;

#[async_trait::async_trait]
impl Authenticator for RejectAll {
    async fn authenticate(&self, _parts: &Parts) -> Result<(), Response> {
        Err(StatusCode::UNAUTHORIZED.into_response())
    }
}

#[tokio::test]
async fn keeps_only_the_callback_outside_the_auth_layer() {
    let ctx = TestApp::with(|options| {
        options.google_client = Some(FakeGoogle::new());
        options.authenticator = Some(Arc::new(RejectAll));
    })
    .await;

    assert_eq!(ctx.get("/api/google/status").await.status(), 401);
    assert_eq!(ctx.post_empty("/api/google/connect").await.status(), 401);
    assert_page(&ctx.get("/api/google/oauth/callback?code=x&state=y").await, 400, "no_pending_flow");
}

#[tokio::test]
async fn syncs_through_the_route_and_needs_a_connected_account() {
    let fake = FakeGoogle::new();
    let calendar = FakeCalendar::new();
    calendar.lists(vec![
        serde_json::from_value(json!({
            "id": "e1", "summary": "Dentist", "htmlLink": "https://www.google.com/calendar/event?eid=e1",
            "start": { "dateTime": "2999-01-01T10:00:00Z" }, "end": { "dateTime": "2999-01-01T11:00:00Z" },
        }))
        .unwrap(),
    ]);
    let (auth, api) = (fake.clone(), calendar.clone());
    let ctx = TestApp::with(|options| {
        options.google_client = Some(auth);
        options.google_calendar_client = Some(api);
        options.server_url = Some(SERVER_URL.into());
    })
    .await;
    assert_error_code(&ctx.post_empty("/api/google/sync").await, 409, Some("not_connected"));

    let state = start(&ctx).await;
    assert_page(
        &ctx.get(&format!("/api/google/oauth/callback?code=c&state={state}")).await,
        200,
        "Google Calendar connected",
    );
    // The callback starts the first import in the background.
    for _ in 0..250 {
        if ctx.get("/api/calendar/events?limit=10").await.json()["items"]
            .as_array()
            .is_some_and(|items| !items.is_empty())
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(calendar.listings().len(), 1);

    // A sync that starts while the callback's import is still finishing shares its answer,
    // so ask again until one runs on its own.
    let mut synced = ctx.post_empty("/api/google/sync").await;
    for _ in 0..5 {
        if synced.json() == json!({ "imported": 0, "updated": 0, "removed": 0 }) {
            break;
        }
        synced = ctx.post_empty("/api/google/sync").await;
    }
    assert_eq!(synced.status(), 200, "{}", synced.text());
    assert_eq!(synced.json(), json!({ "imported": 0, "updated": 0, "removed": 0 }));
    let listed = ctx.get("/api/calendar/events?limit=10").await.json();
    assert_match(
        &listed["items"][0],
        &json!({ "title": "Dentist", "source": "google", "externalUrl": "https://www.google.com/calendar/event?eid=e1" }),
    );

    calendar.on_list(|_| Err(life_board_api::services::google_calendar_client::GoogleCalendarError::RateLimited));
    assert_error_code(&ctx.post_empty("/api/google/sync").await, 502, Some("google_unavailable"));
    assert!(ctx.get("/api/google/status").await.json()["lastSyncError"].is_string());
}
