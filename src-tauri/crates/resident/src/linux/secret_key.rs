//! The key that seals the GitHub and Google tokens in the database.
//!
//! `secret.key.enc` stays the authority: only Electron creates, reads or resets it, so the
//! previous version can still open the profile. This process keeps a copy of the key in its own
//! keyring item, next to the SHA-256 of the `secret.key.enc` it came from. When that file
//! changes (an older version reset the key), the copy is ignored and Electron exports the key
//! again with `--export-secret-key`. Nothing here ever creates a key.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fmt;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use zeroize::{Zeroize, Zeroizing};

pub const KEY_BYTES: usize = 32;
const HASH_BYTES: usize = 32;
const KEY_FILE: &str = "secret.key.enc";
const RESET_FILE: &str = "secret.key.reset";
const SCHEMA: &str = "dev.nathanmota.lifeboard.ResidentSecretKey";
const LABEL: &str = "Life Board secret key";
pub const EXPORT_FLAG: &str = "--export-secret-key";
/// Exit codes of `desktop/src/secret-key-export.ts`.
const EXIT_QUIT: i32 = 3;
const EXIT_NO_KEYRING: i32 = 4;

pub type Attributes = HashMap<&'static str, String>;
pub type KeyringError = Box<dyn std::error::Error + Send + Sync>;

/// The key and whether the API must drop the secrets sealed with a previous one.
pub struct SecretKey {
    key: Zeroizing<Vec<u8>>,
    pub reset_secrets: bool,
}

impl SecretKey {
    /// Hands the bytes over without another copy.
    pub fn into_bytes(mut self) -> Vec<u8> {
        std::mem::take(&mut *self.key)
    }
}

impl fmt::Debug for SecretKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SecretKey")
            .field("key", &"<redacted>")
            .field("reset_secrets", &self.reset_secrets)
            .finish()
    }
}

/// Why there is no key. None of the messages carries key material.
#[derive(Debug)]
pub enum OpenError {
    /// The user chose to quit instead of resetting an unreadable key.
    Quit,
    /// No usable system keyring: no key was read or created.
    NoKeyring,
    Export(String),
    Io(std::io::Error),
}

impl fmt::Display for OpenError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Quit => formatter.write_str("the user quit instead of resetting the secret key"),
            Self::NoKeyring => formatter.write_str("no system keyring can protect the secret key"),
            Self::Export(reason) => write!(formatter, "exporting the secret key failed: {reason}"),
            Self::Io(error) => write!(formatter, "reading {KEY_FILE} failed: {error}"),
        }
    }
}

impl std::error::Error for OpenError {}

/// This process's own keyring item.
pub trait Keyring {
    async fn find(&self, attributes: &Attributes) -> Result<Option<Zeroizing<Vec<u8>>>, KeyringError>;
    async fn save(&self, attributes: &Attributes, label: &str, secret: &[u8]) -> Result<(), KeyringError>;
    async fn delete(&self, attributes: &Attributes) -> Result<(), KeyringError>;
}

/// Gets the key from `secret.key.enc`, creating that file for a new profile.
pub trait Exporter {
    async fn export(&self) -> Result<SecretKey, OpenError>;
}

/// The item of one profile: two profiles never share a key.
pub fn attributes(profile: &Path) -> Attributes {
    HashMap::from([
        ("xdg:schema", SCHEMA.to_owned()),
        ("application", "life-board".to_owned()),
        ("profile", profile.to_string_lossy().into_owned()),
    ])
}

/// The keyring copy when it matches `secret.key.enc`; otherwise the key Electron exports.
pub async fn open(profile: &Path, keyring: &impl Keyring, exporter: &impl Exporter) -> Result<SecretKey, OpenError> {
    let attributes = attributes(profile);
    if let Some(source) = source_hash(profile)? {
        match keyring.find(&attributes).await {
            Ok(Some(copy)) => {
                if let Some(key) = unpack(&copy, &source) {
                    tracing::info!("secret key read from the keyring copy");
                    return Ok(SecretKey { key, reset_secrets: profile.join(RESET_FILE).exists() });
                }
                tracing::info!("the keyring copy of the secret key is outdated or damaged");
                if let Err(error) = keyring.delete(&attributes).await {
                    tracing::warn!("deleting the outdated keyring copy failed: {error}");
                }
            }
            Ok(None) => tracing::info!("no keyring copy of the secret key yet"),
            Err(error) => tracing::warn!("reading the keyring copy failed: {error}"),
        }
    }

    tracing::info!("asking Electron for the secret key");
    let exported = exporter.export().await?;
    match source_hash(profile) {
        Ok(Some(source)) => {
            if let Err(error) = keyring.save(&attributes, LABEL, &pack(&source, &exported.key)).await {
                tracing::warn!("saving the keyring copy failed; exporting again on the next start: {error}");
            }
        }
        Ok(None) => tracing::warn!("{KEY_FILE} is missing after the export; no keyring copy saved"),
        Err(error) => tracing::warn!("reading {KEY_FILE} failed; no keyring copy saved: {error}"),
    }
    Ok(exported)
}

/// Clears the reset marker. Only once the API dropped the secrets sealed with the old key.
pub fn confirm_reset(profile: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(profile.join(RESET_FILE)) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn source_hash(profile: &Path) -> Result<Option<[u8; HASH_BYTES]>, OpenError> {
    match std::fs::read(profile.join(KEY_FILE)) {
        Ok(sealed) => Ok(Some(Sha256::digest(sealed).into())),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(OpenError::Io(error)),
    }
}

/// The item's secret: the hash of `secret.key.enc`, then the key.
fn pack(source: &[u8; HASH_BYTES], key: &[u8]) -> Zeroizing<Vec<u8>> {
    let mut copy = Zeroizing::new(Vec::with_capacity(HASH_BYTES + key.len()));
    copy.extend_from_slice(source);
    copy.extend_from_slice(key);
    copy
}

fn unpack(copy: &[u8], source: &[u8; HASH_BYTES]) -> Option<Zeroizing<Vec<u8>>> {
    let (hash, key) = copy.split_at_checked(HASH_BYTES)?;
    (hash == source && key.len() == KEY_BYTES).then(|| Zeroizing::new(key.to_vec()))
}

/// Starts `life-board-window --export-secret-key` once, with no window.
pub struct ElectronExporter {
    pub binary: PathBuf,
    pub profile: PathBuf,
    pub args: Vec<OsString>,
}

impl Exporter for ElectronExporter {
    async fn export(&self) -> Result<SecretKey, OpenError> {
        let failed = |what: &str, error: std::io::Error| OpenError::Export(format!("{what}: {error}"));
        let mut child = Command::new(&self.binary)
            .args(&self.args)
            .arg(format!("--user-data-dir={}", self.profile.display()))
            .arg(EXPORT_FLAG)
            .env_remove("APPIMAGE") // Keeps the updater off.
            .env_remove("LIFE_BOARD_RESIDENT_URL")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| failed("starting Electron failed", error))?;
        // Room for the line up front, so no reallocation leaves a copy behind.
        let mut output = Zeroizing::new(Vec::with_capacity(4096));
        if let Some(mut stdout) = child.stdout.take() {
            stdout.read_to_end(&mut output).await.map_err(|error| failed("reading Electron's answer failed", error))?;
        }
        let status = child.wait().await.map_err(|error| failed("waiting for Electron failed", error))?;
        match status.code() {
            Some(0) => parse(&output),
            Some(EXIT_QUIT) => Err(OpenError::Quit),
            Some(EXIT_NO_KEYRING) => Err(OpenError::NoKeyring),
            _ => Err(OpenError::Export(format!("Electron ended with {status}"))),
        }
    }
}

/// The sidecar's `secret-key` line.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportLine {
    /// Checked by hand: serde ignores the tag of a tagged struct.
    #[serde(rename = "type")]
    kind: String,
    key: String,
    reset_secrets: bool,
}

impl Drop for ExportLine {
    fn drop(&mut self) {
        self.key.zeroize();
    }
}

/// The first `secret-key` line. Parse errors are not passed on: they may quote the key.
fn parse(output: &[u8]) -> Result<SecretKey, OpenError> {
    let line = output
        .split(|byte| *byte == b'\n')
        .filter_map(|line| serde_json::from_slice::<ExportLine>(line).ok())
        .find(|line| line.kind == "secret-key")
        .ok_or_else(|| OpenError::Export("Electron gave no secret-key line".to_owned()))?;
    let key = STANDARD
        .decode(&line.key)
        .map(Zeroizing::new)
        .map_err(|_| OpenError::Export("the exported key is not base64".to_owned()))?;
    if key.len() != KEY_BYTES {
        return Err(OpenError::Export("the exported key has the wrong size".to_owned()));
    }
    Ok(SecretKey { key, reset_secrets: line.reset_secrets })
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;

    const KEY: [u8; KEY_BYTES] = [7; KEY_BYTES];

    #[derive(Default)]
    struct FakeKeyring {
        items: RefCell<HashMap<String, Vec<u8>>>,
        broken: Cell<bool>,
        saves: Cell<usize>,
        deletes: Cell<usize>,
    }

    impl FakeKeyring {
        fn check(&self) -> Result<(), KeyringError> {
            if self.broken.get() { Err("the keyring is locked".into()) } else { Ok(()) }
        }

        fn put(&self, profile: &Path, secret: Vec<u8>) {
            self.items.borrow_mut().insert(attributes(profile)["profile"].clone(), secret);
        }

        fn get(&self, profile: &Path) -> Option<Vec<u8>> {
            self.items.borrow().get(&attributes(profile)["profile"]).cloned()
        }
    }

    impl Keyring for FakeKeyring {
        async fn find(&self, attributes: &Attributes) -> Result<Option<Zeroizing<Vec<u8>>>, KeyringError> {
            self.check()?;
            Ok(self.items.borrow().get(&attributes["profile"]).cloned().map(Zeroizing::new))
        }

        async fn save(&self, attributes: &Attributes, label: &str, secret: &[u8]) -> Result<(), KeyringError> {
            assert_eq!(label, LABEL);
            self.saves.set(self.saves.get() + 1);
            self.check()?;
            self.items.borrow_mut().insert(attributes["profile"].clone(), secret.to_vec());
            Ok(())
        }

        async fn delete(&self, attributes: &Attributes) -> Result<(), KeyringError> {
            self.deletes.set(self.deletes.get() + 1);
            self.check()?;
            self.items.borrow_mut().remove(&attributes["profile"]);
            Ok(())
        }
    }

    /// Plays Electron: creates `secret.key.enc` and the reset marker for a new profile.
    struct FakeExporter {
        profile: PathBuf,
        calls: Cell<usize>,
        fails: Option<fn() -> OpenError>,
    }

    impl FakeExporter {
        fn new(profile: &Path) -> Self {
            Self { profile: profile.to_owned(), calls: Cell::new(0), fails: None }
        }
    }

    impl Exporter for FakeExporter {
        async fn export(&self) -> Result<SecretKey, OpenError> {
            self.calls.set(self.calls.get() + 1);
            if let Some(error) = self.fails {
                return Err(error());
            }
            let sealed = self.profile.join(KEY_FILE);
            let created = !sealed.exists();
            if created {
                std::fs::write(self.profile.join(RESET_FILE), "").expect("marker");
                std::fs::write(sealed, "sealed by electron").expect("key file");
            }
            Ok(SecretKey { key: Zeroizing::new(KEY.to_vec()), reset_secrets: created })
        }
    }

    fn profile() -> tempfile::TempDir {
        tempfile::tempdir().expect("temp dir")
    }

    fn open_now(profile: &Path, keyring: &FakeKeyring, exporter: &FakeExporter) -> Result<SecretKey, OpenError> {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("runtime")
            .block_on(open(profile, keyring, exporter))
    }

    fn hash_of(profile: &Path) -> [u8; HASH_BYTES] {
        source_hash(profile).expect("hash").expect("key file")
    }

    #[test]
    fn a_new_profile_exports_once_and_keeps_the_reset_until_confirmed() {
        let dir = profile();
        let (keyring, exporter) = (FakeKeyring::default(), FakeExporter::new(dir.path()));
        let key = open_now(dir.path(), &keyring, &exporter).expect("key");
        assert!(key.reset_secrets);
        assert_eq!(exporter.calls.get(), 1);
        assert_eq!(*keyring.get(dir.path()).expect("copy"), *pack(&hash_of(dir.path()), &KEY));
        assert!(dir.path().join(RESET_FILE).exists(), "cleared before the API started");

        // A restart before the API confirmed the reset still resets, from the copy.
        let again = open_now(dir.path(), &keyring, &exporter).expect("key");
        assert!(again.reset_secrets);
        confirm_reset(dir.path()).expect("confirm");
        confirm_reset(dir.path()).expect("confirming twice is fine");
        let key = open_now(dir.path(), &keyring, &exporter).expect("key");
        assert!(!key.reset_secrets);
        assert_eq!(key.into_bytes(), KEY);
        assert_eq!(exporter.calls.get(), 1);
    }

    #[test]
    fn a_matching_copy_is_used_without_electron() {
        let dir = profile();
        std::fs::write(dir.path().join(KEY_FILE), "sealed").expect("key file");
        let (keyring, exporter) = (FakeKeyring::default(), FakeExporter::new(dir.path()));
        keyring.put(dir.path(), pack(&hash_of(dir.path()), &[9; KEY_BYTES]).to_vec());
        let key = open_now(dir.path(), &keyring, &exporter).expect("key");
        assert_eq!(key.into_bytes(), [9; KEY_BYTES]);
        assert_eq!(exporter.calls.get(), 0);
        assert_eq!(keyring.saves.get(), 0);
    }

    #[test]
    fn an_outdated_or_damaged_copy_exports_again() {
        let damaged = |hash: [u8; HASH_BYTES]| {
            [
                pack(&[0; HASH_BYTES], &KEY).to_vec(), // `secret.key.enc` changed since.
                pack(&hash, &KEY[..31]).to_vec(),      // Wrong size.
                hash[..10].to_vec(),                   // Corrupt.
                Vec::new(),
            ]
        };
        for index in 0..4 {
            let dir = profile();
            std::fs::write(dir.path().join(KEY_FILE), "sealed").expect("key file");
            let (keyring, exporter) = (FakeKeyring::default(), FakeExporter::new(dir.path()));
            keyring.put(dir.path(), damaged(hash_of(dir.path()))[index].clone());
            let key = open_now(dir.path(), &keyring, &exporter).expect("key");
            assert!(!key.reset_secrets, "case {index}");
            assert_eq!((exporter.calls.get(), keyring.deletes.get()), (1, 1), "case {index}");
            assert_eq!(*keyring.get(dir.path()).expect("copy"), *pack(&hash_of(dir.path()), &KEY), "case {index}");
        }
    }

    #[test]
    fn a_missing_copy_exports_and_saves_it() {
        let dir = profile();
        std::fs::write(dir.path().join(KEY_FILE), "sealed").expect("key file");
        let (keyring, exporter) = (FakeKeyring::default(), FakeExporter::new(dir.path()));
        open_now(dir.path(), &keyring, &exporter).expect("key");
        assert_eq!((exporter.calls.get(), keyring.saves.get(), keyring.deletes.get()), (1, 1, 0));
    }

    #[test]
    fn a_failed_export_stops_the_start_and_creates_no_key() {
        let failures: [fn() -> OpenError; 3] =
            [|| OpenError::Quit, || OpenError::NoKeyring, || OpenError::Export("crashed".to_owned())];
        for fails in failures {
            let dir = profile();
            let keyring = FakeKeyring::default();
            let exporter = FakeExporter { fails: Some(fails), ..FakeExporter::new(dir.path()) };
            let error = open_now(dir.path(), &keyring, &exporter).expect_err("no key");
            assert_eq!(error.to_string(), fails().to_string());
            assert!(!dir.path().join(KEY_FILE).exists() && !dir.path().join(RESET_FILE).exists());
            assert_eq!(keyring.saves.get(), 0);
        }
    }

    #[test]
    fn a_keyring_failure_does_not_stop_the_app() {
        let dir = profile();
        std::fs::write(dir.path().join(KEY_FILE), "sealed").expect("key file");
        let (keyring, exporter) = (FakeKeyring::default(), FakeExporter::new(dir.path()));
        keyring.broken.set(true);
        let key = open_now(dir.path(), &keyring, &exporter).expect("key");
        assert_eq!(key.into_bytes(), KEY);
        assert_eq!((exporter.calls.get(), keyring.saves.get()), (1, 1));
        // Exports again next time, since nothing was saved.
        open_now(dir.path(), &keyring, &exporter).expect("key");
        assert_eq!(exporter.calls.get(), 2);
    }

    #[test]
    fn an_unreadable_key_file_stops_the_start() {
        let dir = profile();
        std::fs::create_dir(dir.path().join(KEY_FILE)).expect("a folder in its place");
        let (keyring, exporter) = (FakeKeyring::default(), FakeExporter::new(dir.path()));
        assert!(matches!(open_now(dir.path(), &keyring, &exporter), Err(OpenError::Io(_))));
        assert_eq!(exporter.calls.get(), 0);
    }

    #[test]
    fn two_profiles_use_different_items() {
        let (first, second) = (profile(), profile());
        let keyring = FakeKeyring::default();
        for dir in [&first, &second] {
            open_now(dir.path(), &keyring, &FakeExporter::new(dir.path())).expect("key");
        }
        assert_eq!(keyring.items.borrow().len(), 2);
        assert_ne!(attributes(first.path()), attributes(second.path()));
        assert_eq!(attributes(first.path())["profile"], first.path().to_string_lossy());
    }

    #[test]
    fn parses_the_export_line_among_other_output() {
        let line = format!(
            "Gtk-Message: noise\n{{\"type\":\"secret-key\",\"key\":\"{}\",\"resetSecrets\":true}}\n",
            STANDARD.encode(KEY)
        );
        let key = parse(line.as_bytes()).expect("key");
        assert!(key.reset_secrets);
        assert_eq!(key.into_bytes(), KEY);
    }

    #[test]
    fn rejects_a_bad_export_without_quoting_it() {
        let secret = STANDARD.encode(KEY);
        for output in [
            String::new(),
            format!("{{\"type\":\"ready\",\"key\":\"{secret}\",\"resetSecrets\":false}}"),
            format!("{{\"type\":\"secret-key\",\"key\":\"{secret}\",\"resetSecrets\":\"{secret}\"}}"),
            "{\"type\":\"secret-key\",\"key\":\"%%%\",\"resetSecrets\":false}".to_owned(),
            format!("{{\"type\":\"secret-key\",\"key\":\"{}\",\"resetSecrets\":false}}", STANDARD.encode([1; 16])),
        ] {
            let error = parse(output.as_bytes()).expect_err("rejected");
            assert!(!error.to_string().contains(&secret) && !format!("{error:?}").contains(&secret), "{error}");
        }
    }

    #[test]
    fn keeps_the_key_out_of_debug_output() {
        let key = SecretKey { key: Zeroizing::new(KEY.to_vec()), reset_secrets: true };
        let debug = format!("{key:?}");
        assert_eq!(debug, "SecretKey { key: \"<redacted>\", reset_secrets: true }");
        assert!(!debug.contains(&STANDARD.encode(KEY)) && !debug.contains("7, 7"));
    }

    #[test]
    fn describes_each_failure() {
        let io = OpenError::Io(std::io::Error::other("denied"));
        assert_eq!(io.to_string(), "reading secret.key.enc failed: denied");
        assert!(OpenError::Quit.to_string().contains("quit"));
        assert!(OpenError::NoKeyring.to_string().contains("keyring"));
    }
}
