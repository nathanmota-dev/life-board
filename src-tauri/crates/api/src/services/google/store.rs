//! The `google_settings` row. Every write stamps `updated_at`.

use rusqlite::{OptionalExtension, params};

use super::SETTINGS_ID;
use crate::db::Db;
use crate::db::columns::{Timestamp, to_millis};
use crate::db::schema::google::GoogleSettings;
use crate::error::ApiResult;
use crate::services::crypto::SealedSecret;

pub async fn find(db: &Db) -> ApiResult<Option<GoogleSettings>> {
    Ok(db
        .call(|conn| {
            conn.query_row("SELECT * FROM google_settings WHERE id = ?", [SETTINGS_ID], GoogleSettings::from_row)
                .optional()
        })
        .await?)
}

/// Creates the row for a newly connected account, or replaces the account and
/// refresh token of an existing one.
pub async fn save_account(db: &Db, email: String, refresh_token: SealedSecret, now: Timestamp) -> ApiResult<()> {
    db.call(move |conn| {
        conn.execute(
            "INSERT INTO google_settings (id, email, refresh_token_ciphertext, refresh_token_iv, refresh_token_tag, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6) ON CONFLICT(id) DO UPDATE SET email = excluded.email, refresh_token_ciphertext = excluded.refresh_token_ciphertext, refresh_token_iv = excluded.refresh_token_iv, refresh_token_tag = excluded.refresh_token_tag, updated_at = excluded.updated_at",
            params![SETTINGS_ID, email, refresh_token.ciphertext, refresh_token.iv, refresh_token.tag, to_millis(now)],
        )
    })
    .await?;
    Ok(())
}

/// Replaces the refresh token when Google hands out a new one on refresh.
pub async fn save_refresh_token(db: &Db, refresh_token: SealedSecret, now: Timestamp) -> ApiResult<()> {
    db.call(move |conn| {
        conn.execute(
            "UPDATE google_settings SET refresh_token_ciphertext = ?1, refresh_token_iv = ?2, refresh_token_tag = ?3, updated_at = ?4 WHERE id = ?5",
            params![refresh_token.ciphertext, refresh_token.iv, refresh_token.tag, to_millis(now), SETTINGS_ID],
        )
    })
    .await?;
    Ok(())
}

/// Drops the refresh token. `forget_account` also clears the email and the sync
/// state (disconnect); otherwise the email stays so Settings can offer Reconnect.
pub async fn clear_refresh_token(db: &Db, forget_account: bool, now: Timestamp) -> ApiResult<()> {
    let sql = if forget_account {
        "UPDATE google_settings SET email = NULL, refresh_token_ciphertext = NULL, refresh_token_iv = NULL, refresh_token_tag = NULL, last_sync_at = NULL, last_sync_error = NULL, updated_at = ?1 WHERE id = ?2"
    } else {
        "UPDATE google_settings SET refresh_token_ciphertext = NULL, refresh_token_iv = NULL, refresh_token_tag = NULL, updated_at = ?1 WHERE id = ?2"
    };
    db.call(move |conn| conn.execute(sql, params![to_millis(now), SETTINGS_ID])).await?;
    Ok(())
}

/// Changes made in Life Board that are still waiting to reach Google.
pub async fn pending_changes(db: &Db) -> ApiResult<i64> {
    Ok(db
        .call(|conn| {
            conn.query_row("SELECT COUNT(*) FROM calendar_events WHERE sync_state IS NOT NULL", [], |row| row.get(0))
        })
        .await?)
}
