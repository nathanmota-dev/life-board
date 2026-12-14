//! The MVP's own profile. It never touches the installed app's data.

use std::ffi::{OsStr, OsString};
use std::io::{Error, ErrorKind, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

const REAL_PROFILE: &str = "life-board-app";
const MVP_PROFILE: &str = "life-board-app-mvp";
const KEY_FILE: &str = "mvp.key";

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

/// The profile's key and whether it was just created. MVP only: a file instead of the keyring.
pub fn key(profile: &Path) -> std::io::Result<(Vec<u8>, bool)> {
    let path = profile.join(KEY_FILE);
    if path.exists() {
        let key = STANDARD.decode(std::fs::read(path)?).map_err(|error| Error::new(ErrorKind::InvalidData, error))?;
        return Ok((key, false));
    }
    let mut key = vec![0; 32];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut key)?;
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
    file.write_all(STANDARD.encode(&key).as_bytes())?;
    Ok((key, true))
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
    fn keeps_the_key_between_runs() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (key, created) = key(dir.path()).expect("new key");
        assert!(created && key.len() == 32);
        assert_eq!(super::key(dir.path()).expect("saved key"), (key, false));
    }

    #[test]
    fn splits_its_own_arguments_from_electrons() {
        let args = Args::parse(["--no-sandbox", "--hidden", "--user-data-dir=/tmp/x"].map(OsString::from));
        assert_eq!(args, Args { hidden: true, profile: Some("/tmp/x".into()), rest: vec!["--no-sandbox".into()] });
    }
}
