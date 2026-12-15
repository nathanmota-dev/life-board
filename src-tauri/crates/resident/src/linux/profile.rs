//! The MVP's own profile. It never touches the installed app's data.

use std::ffi::{OsStr, OsString};
use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};

const REAL_PROFILE: &str = "life-board-app";
const MVP_PROFILE: &str = "life-board-app-mvp";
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

/// Creates the profile folder and refuses the installed app's one, also through a symlink.
pub fn prepare(requested: Option<PathBuf>, config: &Path) -> std::io::Result<PathBuf> {
    let profile = requested.unwrap_or_else(|| config.join(MVP_PROFILE));
    if profile.file_name() == Some(OsStr::new(REAL_PROFILE)) {
        return Err(refused());
    }
    std::fs::create_dir_all(&profile)?;
    let profile = profile.canonicalize()?;
    let real = config.join(REAL_PROFILE);
    if profile.file_name() == Some(OsStr::new(REAL_PROFILE)) || real.canonicalize().is_ok_and(|real| real == profile) {
        return Err(refused());
    }
    Ok(profile)
}

fn refused() -> Error {
    Error::new(ErrorKind::PermissionDenied, "the MVP refuses to run on the installed app's profile")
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
    use super::*;

    #[test]
    fn refuses_the_installed_profile() {
        let config = tempfile::tempdir().expect("temp dir");
        let real = config.path().join(REAL_PROFILE);
        std::fs::create_dir(&real).expect("real profile");
        let link = config.path().join("link");
        std::os::unix::fs::symlink(&real, &link).expect("symlink");
        for path in [real.clone(), real.join("../life-board-app"), link, real.join(".")] {
            assert!(prepare(Some(path.clone()), config.path()).is_err(), "{path:?}");
        }
        let profile = prepare(None, config.path()).expect("MVP profile");
        assert_eq!(profile.file_name(), Some(OsStr::new(MVP_PROFILE)));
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
