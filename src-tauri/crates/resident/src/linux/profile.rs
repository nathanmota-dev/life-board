//! Profile folder and command-line arguments of the resident process.

use std::ffi::OsString;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

const DEFAULT_PROFILE: &str = "life-board-app";
/// The MVP's plain-text key, replaced by `secret.key.enc` and the keyring copy.
const MVP_KEY_FILE: &str = "mvp.key";

#[derive(Debug, PartialEq, Eq)]
pub struct Args {
    pub hidden: bool,
    pub profile: Option<PathBuf>,
    /// Passed on to Electron.
    pub rest: Vec<OsString>,
}

impl Args {
    pub fn parse(args: impl IntoIterator<Item = OsString>) -> Self {
        let mut parsed = Self { hidden: false, profile: None, rest: Vec::new() };
        for arg in args {
            if arg == "--hidden" {
                parsed.hidden = true;
            } else if let Some(path) = arg.to_str().and_then(|arg| arg.strip_prefix("--user-data-dir=")) {
                parsed.profile = Some(path.into());
            } else {
                parsed.rest.push(arg);
            }
        }
        parsed
    }
}

/// Creates the profile folder (`~/.config/life-board-app` by default) and returns its canonical path.
pub fn prepare(requested: Option<PathBuf>, config: &Path) -> std::io::Result<PathBuf> {
    let profile = requested.unwrap_or_else(|| config.join(DEFAULT_PROFILE));
    std::fs::create_dir_all(&profile)?;
    profile.canonicalize()
}

/// Deletes the plain-text key the MVP left behind; the keyring now protects the key.
pub fn remove_mvp_key(profile: &Path) {
    match std::fs::remove_file(profile.join(MVP_KEY_FILE)) {
        Ok(()) => tracing::info!("removed the MVP's plain-text key"),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => tracing::warn!("removing the MVP's plain-text key failed: {error}"),
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use std::ffi::OsStr;

    use super::*;

    #[test]
    fn uses_the_real_profile_by_default_and_canonicalizes_custom_paths() {
        let config = tempfile::tempdir().expect("temp dir");
        let default = prepare(None, config.path()).expect("default profile");
        assert_eq!(default.file_name(), Some(OsStr::new(DEFAULT_PROFILE)));
        assert_eq!(default, config.path().join(DEFAULT_PROFILE).canonicalize().expect("canonical"));

        let link = config.path().join("link");
        std::os::unix::fs::symlink(&default, &link).expect("symlink");
        assert_eq!(prepare(Some(link), config.path()).expect("symlink"), default);

        let custom = config.path().join("other");
        let prepared = prepare(Some(custom.clone()), config.path()).expect("custom");
        assert_eq!(prepared, custom.canonicalize().expect("canonical custom"));
    }

    #[test]
    fn removes_the_mvp_key() {
        let dir = tempfile::tempdir().expect("temp dir");
        remove_mvp_key(dir.path());
        std::fs::write(dir.path().join(MVP_KEY_FILE), "plain").expect("MVP key");
        remove_mvp_key(dir.path());
        assert!(!dir.path().join(MVP_KEY_FILE).exists());
        std::fs::create_dir(dir.path().join(MVP_KEY_FILE)).expect("a folder in its place");
        remove_mvp_key(dir.path());
    }

    #[test]
    fn splits_its_own_arguments_from_electrons() {
        let args = Args::parse(["--no-sandbox", "--hidden", "--user-data-dir=/tmp/x"].map(OsString::from));
        assert_eq!(args, Args { hidden: true, profile: Some("/tmp/x".into()), rest: vec!["--no-sandbox".into()] });
    }
}
