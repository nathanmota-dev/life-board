//! The resident owns updates.json and checks for new releases even with no window.

mod feed;
mod history;

use std::future::pending;
use std::path::Path;
use std::time::Duration;

use semver::Version;
use serde::Serialize;
use tokio::task::JoinHandle;

pub use feed::Installation;
use feed::Source;
pub use history::History;
use history::Store;

const DAY: i64 = 24 * 60 * 60 * 1000;
const RETRIES: [i64; 3] = [5 * 60_000, 30 * 60_000, 2 * 60 * 60_000];

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Release {
    version: String,
    url: String,
    release_date: Option<String>,
    notes: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CheckError {
    Network,
    Metadata,
    Storage,
}

type CheckResult = Result<Option<Release>, CheckError>;
type Request = (u64, u64); // Window generation and request id.

pub struct Checked {
    pub history: History,
    pub error: Option<CheckError>,
    pub notify: Option<String>,
    pub requests: Vec<Request>,
}

pub struct Updates {
    source: Option<Source>,
    store: Store,
    history: History,
    checking: Option<JoinHandle<CheckResult>>,
    requests: Vec<Request>,
}

impl Updates {
    pub fn new(profile: &Path, source: Option<Source>) -> Self {
        let store = Store::new(profile);
        Self { source, history: store.load(super::now_ms()), store, checking: None, requests: Vec::new() }
    }

    pub fn request(&mut self, generation: u64, id: u64) -> Option<Checked> {
        self.requests.push((generation, id));
        if self.checking.is_some() {
            return None;
        }
        self.start(super::now_ms())
    }

    /// Safe to poll in select: a manual check joins the in-flight request.
    pub async fn next(&mut self) -> Checked {
        if self.source.is_none() {
            return pending().await;
        }
        loop {
            if let Some(check) = &mut self.checking {
                let result = check.await.unwrap_or(Err(CheckError::Network));
                self.checking = None;
                return self.complete(result, super::now_ms());
            }
            let now = super::now_ms();
            self.history.next_check = self.history.next_check.min(now + DAY);
            if self.history.next_check <= now {
                if let Some(outcome) = self.start(now) {
                    return outcome;
                }
            } else {
                // Check the wall clock again after a clock change or suspend.
                let delay = (self.history.next_check - now).min(60_000);
                tokio::time::sleep(Duration::from_millis(delay as u64)).await;
            }
        }
    }

    fn start(&mut self, now: i64) -> Option<Checked> {
        let Some(source) = self.source.clone() else { return Some(self.outcome(Some(CheckError::Metadata), None)) };
        self.history.last_attempt = Some(now);
        self.history.next_check = now + DAY;
        if self.store.save(&self.history).is_err() {
            return Some(self.complete(Err(CheckError::Storage), now));
        }
        self.checking = Some(tokio::spawn(source.check()));
        None
    }

    fn complete(&mut self, result: CheckResult, now: i64) -> Checked {
        let error = match result {
            Ok(release) => {
                let mut success = self.history.clone();
                success.last_success = Some(now);
                success.failures = 0;
                success.next_check = now + DAY;
                let announce = release.as_ref().filter(|release| {
                    success.last_notified.as_deref().and_then(version).is_none_or(|last| {
                        version(&release.version).is_some_and(|candidate| candidate.cmp_precedence(&last).is_gt())
                    })
                });
                let notify = announce.map(|release| release.version.clone());
                if notify.is_some() {
                    success.last_notified.clone_from(&notify);
                }
                success.release = release;
                if self.store.save(&success).is_ok() {
                    self.history = success;
                    return self.outcome(None, notify);
                }
                CheckError::Storage
            }
            Err(error) => error,
        };
        self.history.next_check = now + RETRIES.get(self.history.failures).copied().unwrap_or(DAY);
        self.history.failures = (self.history.failures + 1).min(RETRIES.len() + 1);
        if self.store.save(&self.history).is_err() {
            return self.outcome(Some(CheckError::Storage), None);
        }
        self.outcome(Some(error), None)
    }

    fn outcome(&mut self, error: Option<CheckError>, notify: Option<String>) -> Checked {
        Checked { history: self.history.clone(), error, notify, requests: std::mem::take(&mut self.requests) }
    }
}

fn version(text: &str) -> Option<Version> {
    if text.len() > 256 {
        return None;
    }
    let version = Version::parse(text.strip_prefix('v').unwrap_or(text)).ok()?;
    [version.major, version.minor, version.patch]
        .into_iter()
        .all(|part| part <= 9_007_199_254_740_991)
        .then_some(version)
}

fn release_url(version: &str) -> String {
    // Only the plus sign in a valid SemVer needs encodeURIComponent-style escaping.
    format!("https://github.com/nathanmota-dev/life-board/releases/tag/v{}", version.replace('+', "%2B"))
}

fn truncate_notes(mut notes: Option<String>) -> Option<String> {
    let text = notes.as_mut()?;
    let mut units = 0;
    if let Some((end, _)) = text.char_indices().find(|(_, ch)| {
        units += ch.len_utf16();
        units > 20_000
    }) {
        text.truncate(end);
    }
    notes.filter(|text| !text.is_empty())
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    fn release(version: &str) -> Release {
        Release { version: version.into(), url: release_url(version), release_date: None, notes: None }
    }

    #[test]
    fn retries_at_the_existing_intervals_and_resets_after_success() {
        let profile = tempfile::tempdir().expect("profile");
        let mut updates = Updates::new(profile.path(), None);
        let now = 50;
        for (index, wait) in [RETRIES[0], RETRIES[1], RETRIES[2], DAY, DAY].into_iter().enumerate() {
            let outcome = updates.complete(Err(CheckError::Network), now);
            assert_eq!(outcome.error, Some(CheckError::Network));
            assert_eq!(outcome.history.next_check, now + wait);
            assert_eq!(outcome.history.failures, (index + 1).min(4));
        }
        let outcome = updates.complete(Ok(None), now);
        assert_eq!(outcome.history.last_success, Some(now));
        assert_eq!(outcome.history.next_check, now + DAY);
        assert_eq!(outcome.history.failures, 0);
    }

    #[test]
    fn an_update_is_announced_once_even_after_restart_or_network_failure() {
        let profile = tempfile::tempdir().expect("profile");
        let mut updates = Updates::new(profile.path(), None);
        assert_eq!(updates.complete(Ok(Some(release("1.6.0"))), 100).notify.as_deref(), Some("1.6.0"));
        assert_eq!(updates.complete(Err(CheckError::Network), 101).history.release, Some(release("1.6.0")));

        let mut updates = Updates::new(profile.path(), None);
        assert_eq!(updates.complete(Ok(Some(release("1.6.0+other"))), 200).notify, None);
        assert_eq!(updates.complete(Ok(Some(release("1.5.2"))), 201).notify, None);
        assert_eq!(updates.complete(Ok(Some(release("1.7.0"))), 202).notify.as_deref(), Some("1.7.0"));
    }

    #[test]
    fn failed_writes_prevent_announcing_the_release() {
        let dir = tempfile::tempdir().expect("profile");
        std::fs::create_dir(dir.path().join("updates.json")).expect("cannot replace directory");
        let mut updates = Updates::new(dir.path(), None);
        let outcome = updates.complete(Ok(Some(release("1.6.0"))), 100);
        assert_eq!(outcome.notify, None);
        assert_eq!(outcome.error, Some(CheckError::Storage));
        assert_eq!(outcome.history.last_success, None);
    }

    #[tokio::test]
    async fn concurrent_manual_checks_join_the_active_check() {
        let dir = tempfile::tempdir().expect("profile");
        let mut updates = Updates::new(dir.path(), None);
        assert_eq!(updates.request(1, 1).expect("unsupported installation").error, Some(CheckError::Metadata));

        // Substitute the result of an in-flight request without touching the network.
        updates.checking = Some(tokio::spawn(async { Ok(Some(release("1.6.0"))) }));
        assert!(updates.request(1, 2).is_none());
        assert!(updates.request(2, 1).is_none());
        let result = updates.checking.take().expect("in flight").await.expect("joined");
        assert_eq!(updates.complete(result, 100).requests, [(1, 2), (2, 1)]);
    }

    fn unreachable_source(dir: &Path) -> Source {
        let binary = feed::tests::package(dir, Some("deb"));
        Installation::detect(&binary, None).expect("DEB").source
    }

    #[tokio::test]
    async fn a_due_check_records_the_failure_and_waits_to_retry() {
        let installation = tempfile::tempdir().expect("installation");
        let profile = tempfile::tempdir().expect("profile");
        let mut updates = Updates::new(profile.path(), Some(unreachable_source(installation.path())));
        let before = super::super::now_ms();
        let outcome = tokio::time::timeout(Duration::from_secs(60), updates.next()).await.expect("check finished");
        assert_eq!(outcome.error, Some(CheckError::Network));
        assert!(outcome.requests.is_empty());
        assert_eq!(outcome.history.failures, 1);
        assert!(outcome.history.last_attempt.is_some_and(|attempt| attempt >= before));
        assert!(outcome.history.next_check >= before + RETRIES[0]);
        assert_eq!(Store::new(profile.path()).load(super::super::now_ms()), outcome.history);
    }

    #[tokio::test]
    async fn a_check_that_cannot_save_its_history_is_a_storage_error() {
        let installation = tempfile::tempdir().expect("installation");
        let profile = tempfile::tempdir().expect("profile");
        std::fs::create_dir(profile.path().join("updates.json")).expect("block the history");
        let mut updates = Updates::new(profile.path(), Some(unreachable_source(installation.path())));
        let outcome = updates.request(3, 9).expect("answered at once");
        assert_eq!(outcome.error, Some(CheckError::Storage));
        assert_eq!(outcome.requests, [(3, 9)]);
        assert!(updates.checking.is_none());
    }

    #[test]
    fn truncates_notes_at_the_same_utf16_limit_without_splitting_an_emoji() {
        let notes = "a".repeat(19_999) + "🎉";
        assert_eq!(truncate_notes(Some(notes)).expect("notes").len(), 19_999);
    }
}
