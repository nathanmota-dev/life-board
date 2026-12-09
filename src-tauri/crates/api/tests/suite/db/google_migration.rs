use life_board_api::db::Db;
use life_board_api::services::github::GithubService;
use life_board_api::services::google::GoogleService;
use std::sync::Arc;

use crate::common::google::{CLIENT_ID, CLIENT_SECRET, EMAIL, FakeGoogle, REFRESH_TOKEN, TestClock, google_service};
use crate::common::{FakeGithub, RecordingLogger, crypto, migrations_before, temp_dir};

#[tokio::test]
async fn upgrades_from_before_0009_keeping_the_data_and_starting_without_google() {
    let dir = temp_dir("google-migration-");
    let path = dir.path().join("legacy.db");
    let legacy = Db::open_with(&path, migrations_before("0009")).await.unwrap();
    legacy
        .call(|conn| {
            conn.execute_batch(
                "INSERT INTO tasks (id, title, tags, linked_thought_ids, created_at, updated_at) VALUES ('kept', 'Kept task', '[]', '[]', 1792195200000, 1792195200000);
                 INSERT INTO github_settings (id, token_ciphertext, token_iv, token_tag, login, created_at, updated_at) VALUES ('default', 'c', 'i', 't', 'octocat', 1792195200000, 1792195200000);",
            )
        })
        .await
        .unwrap();
    legacy.close().await.unwrap();

    let upgraded = Db::open(&path).await.unwrap();
    let title: String = upgraded
        .call(|conn| conn.query_row("SELECT title FROM tasks WHERE id = 'kept'", [], |row| row.get(0)))
        .await
        .unwrap();
    assert_eq!(title, "Kept task");
    let github =
        GithubService::new(upgraded.clone(), FakeGithub::new(), crypto(3), Arc::new(RecordingLogger::default()));
    assert_eq!(github.status().await.unwrap().login.as_deref(), Some("octocat"));
    let google: GoogleService = google_service(&upgraded, &FakeGoogle::new(), &TestClock::new());
    let status = google.status().await.unwrap();
    assert!(status.available && !status.connected);
    drop((github, google));
    upgraded.close().await.unwrap();
}

#[tokio::test]
async fn upgrades_from_before_0012_keeping_the_connected_account() {
    let dir = temp_dir("google-migration-");
    let path = dir.path().join("legacy.db");
    let legacy = Db::open_with(&path, migrations_before("0012")).await.unwrap();
    let clock = TestClock::new();
    let sealed = crypto(3).seal(REFRESH_TOKEN).unwrap();
    legacy
        .call(move |conn| {
            conn.execute(
                "INSERT INTO google_settings (id, email, client_id_ciphertext, client_id_iv, client_id_tag, client_secret_ciphertext, client_secret_iv, client_secret_tag, refresh_token_ciphertext, refresh_token_iv, refresh_token_tag, created_at, updated_at) VALUES ('default', ?1, 'c', 'i', 't', 'c', 'i', 't', ?2, ?3, ?4, 1, 1)",
                rusqlite::params![EMAIL, sealed.ciphertext, sealed.iv, sealed.tag],
            )
        })
        .await
        .unwrap();
    legacy.close().await.unwrap();

    let upgraded = Db::open(&path).await.unwrap();
    let fake = FakeGoogle::new();
    let google = google_service(&upgraded, &fake, &clock);
    let status = google.status().await.unwrap();
    assert!(status.connected && status.available);
    assert_eq!(status.email.as_deref(), Some(EMAIL));
    assert_eq!(google.access_token().await.unwrap(), "access-1");
    assert_eq!(fake.calls().last().unwrap(), &format!("refresh({CLIENT_ID}:{CLIENT_SECRET}, {REFRESH_TOKEN})"));
    let columns: Vec<String> = upgraded
        .call(|conn| {
            let mut statement = conn.prepare("SELECT name FROM pragma_table_info('google_settings')")?;
            statement.query_map([], |row| row.get(0))?.collect()
        })
        .await
        .unwrap();
    assert!(!columns.iter().any(|column| column.starts_with("client_")), "{columns:?}");
    drop(google);
    upgraded.close().await.unwrap();
}
