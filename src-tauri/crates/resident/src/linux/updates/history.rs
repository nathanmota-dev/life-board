use std::io::{self, Read};
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

use super::{DAY, RETRIES, Release, release_url, truncate_notes, version};

const FILE: &str = "updates.json";
const MAX_HISTORY_BYTES: u64 = 256 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct History {
    pub last_attempt: Option<i64>,
    pub last_success: Option<i64>,
    pub next_check: i64,
    pub failures: usize,
    pub last_notified: Option<String>,
    pub release: Option<Release>,
}

pub struct Store(PathBuf);

impl Store {
    pub fn new(profile: &Path) -> Self {
        Self(profile.join(FILE))
    }

    pub fn load(&self, now: i64) -> History {
        let mut data = Vec::new();
        if std::fs::File::open(&self.0)
            .and_then(|file| file.take(MAX_HISTORY_BYTES + 1).read_to_end(&mut data))
            .is_err()
            || data.len() as u64 > MAX_HISTORY_BYTES
        {
            return History::default();
        }
        let Ok(input) = serde_json::from_slice::<Value>(&data) else { return History::default() };
        let timestamp = |field: &str, max: i64| {
            input[field].as_f64().filter(|value| *value >= 0.0).map(|value| (value as i64).min(max))
        };
        let valid_version = |input: &Value| input.as_str().filter(|text| version(text).is_some()).map(str::to_owned);
        let release = valid_version(&input["release"]["version"]).map(|version| Release {
            url: release_url(&version),
            version,
            release_date: input["release"]["releaseDate"].as_str().map(str::to_owned),
            notes: truncate_notes(input["release"]["notes"].as_str().map(str::to_owned)),
        });
        History {
            last_attempt: timestamp("lastAttempt", now),
            last_success: timestamp("lastSuccess", now),
            next_check: timestamp("nextCheck", now + DAY).unwrap_or_default(),
            failures: input["failures"]
                .as_f64()
                .filter(|value| *value >= 0.0 && value.fract() == 0.0)
                .map_or(0, |value| (value as usize).min(RETRIES.len() + 1)),
            last_notified: valid_version(&input["lastNotified"]),
            release,
        }
    }

    pub fn save(&self, history: &History) -> io::Result<()> {
        let parent = self.0.parent().ok_or_else(|| io::Error::other("the update history has no directory"))?;
        let mut staged = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer(&mut staged, history)?;
        staged.as_file().sync_all()?;
        staged.persist(&self.0)?;
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn loads_and_rewrites_the_1_5_1_history_format() {
        let dir = tempfile::tempdir().expect("profile");
        let file = dir.path().join(FILE);
        std::fs::write(&file, r#"{"lastAttempt":1735900001482,"lastSuccess":1735900001971,"nextCheck":1735986401971,"failures":0,"lastNotified":"1.5.2","release":{"version":"1.5.2","url":"https://github.com/nathanmota-dev/life-board/releases/tag/v1.5.2","releaseDate":"2025-01-03T13:03:27.000Z","notes":"Fix startup"}}"#).expect("history");
        let store = Store::new(dir.path());
        let now = 1735900002000;
        let history = store.load(now);
        assert_eq!(history.last_success, Some(1735900001971));
        assert_eq!(history.next_check, 1735986401971);
        assert_eq!(history.last_notified.as_deref(), Some("1.5.2"));
        assert_eq!(history.release.as_ref().and_then(|release| release.notes.as_deref()), Some("Fix startup"));
        store.save(&history).expect("replace atomically");
        assert_eq!(store.load(now), history);
        assert_eq!(file.metadata().expect("file").permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn clamps_clock_rollbacks_and_ignores_invalid_fields_independently() {
        let dir = tempfile::tempdir().expect("profile");
        let file = dir.path().join(FILE);
        let store = Store::new(dir.path());
        assert_eq!(store.load(100), History::default());
        std::fs::write(&file, "invalid").expect("history");
        assert_eq!(store.load(100), History::default());
        std::fs::write(&file, r#"{"lastAttempt":200,"lastSuccess":-8,"nextCheck":900000000,"failures":40,"lastNotified":"bad","release":{"version":"1.5.2","url":"bad","notes":false}}"#).expect("history");
        let history = store.load(100);
        assert_eq!(history.last_attempt, Some(100));
        assert_eq!(history.last_success, None);
        assert_eq!(history.next_check, 100 + DAY);
        assert_eq!(history.failures, RETRIES.len() + 1);
        assert_eq!(history.last_notified, None);
        let release = history.release.expect("release kept");
        assert!(release.url.ends_with("/tag/v1.5.2"));
        assert_eq!(release.notes, None);
    }

    #[test]
    fn a_history_without_a_directory_is_not_saved() {
        let error = Store(PathBuf::from("/")).save(&History::default()).expect_err("no directory");
        assert_eq!(error.to_string(), "the update history has no directory");
    }
}
