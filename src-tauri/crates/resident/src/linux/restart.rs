//! Starts the installed app outside the old mount, after the old resident exits.

use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};

use rustix::fs::{Access, access};

const RELAUNCH: &str = r#"
trap '' HUP
IFS= read -r decision && [ "$decision" = restart ] || exit 0
pid=$1
shift
while kill -0 "$pid" 2>/dev/null; do /bin/sleep 0.2; done
exec "$@" </dev/null
"#;

pub struct Restart {
    executable: PathBuf,
    args: Vec<OsString>,
}

impl Restart {
    pub fn new(executable: PathBuf, args: &[OsString], profile: &Path) -> Self {
        let mut args = args.iter().filter(|argument| *argument != "--hidden").cloned().collect::<Vec<_>>();
        let mut profile_arg = OsString::from("--user-data-dir=");
        profile_arg.push(profile);
        args.push(profile_arg);
        Self { executable, args }
    }

    /// The helper starts before quitting, but will only run the new app once committed.
    pub fn prepare(&self, socket: &Path) -> io::Result<Handoff> {
        check_executable(&self.executable)?;
        let runtime = socket.parent().ok_or_else(|| io::Error::other("the instance socket has no directory"))?;
        access(runtime, Access::WRITE_OK | Access::EXEC_OK)?;
        self.prepare_for(std::process::id())
    }

    fn prepare_for(&self, old_pid: u32) -> io::Result<Handoff> {
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", RELAUNCH, "life-board-relaunch", &old_pid.to_string()])
            .arg(&self.executable)
            .args(&self.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .process_group(0);
        if let Some(mount) = std::env::var_os("APPDIR").filter(|mount| !mount.is_empty()) {
            // AppRun can add directories from the mount to these search paths.
            for name in ["PATH", "LD_LIBRARY_PATH", "XDG_DATA_DIRS", "GSETTINGS_SCHEMA_DIR"] {
                if let Some(paths) = std::env::var_os(name) {
                    command.env_remove(name);
                    if let Some(clean) = outside_mount(&paths, Path::new(&mount))? {
                        command.env(name, clean);
                    }
                }
            }
            // The helper must also stop holding the old AppImage's working directory open.
            let original = std::env::var_os("OWD")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute() && path.is_dir() && !path.starts_with(&mount));
            command.current_dir(original.as_deref().or_else(|| self.executable.parent()).unwrap_or(Path::new("/")));
        }
        for name in ["APPDIR", "APPIMAGE", "ARGV0", "OWD", "LIFE_BOARD_RESIDENT_URL", "XDG_ACTIVATION_TOKEN"] {
            command.env_remove(name);
        }
        let mut child = command.spawn()?;
        let input = child.stdin.take().ok_or_else(|| io::Error::other("the restart helper has no input"))?;
        Ok(Handoff { child, input: Some(input) })
    }
}

fn check_executable(path: &Path) -> io::Result<()> {
    if !path.is_absolute() || !path.metadata()?.is_file() {
        return Err(io::Error::other("the installed executable is not a file"));
    }
    Ok(access(path, Access::EXEC_OK)?)
}

fn outside_mount(paths: &OsStr, mount: &Path) -> io::Result<Option<OsString>> {
    let paths = std::env::split_paths(paths).filter(|path| !path.starts_with(mount)).collect::<Vec<_>>();
    if paths.is_empty() {
        return Ok(None);
    }
    std::env::join_paths(paths).map(Some).map_err(io::Error::other)
}

pub struct Handoff {
    child: Child,
    input: Option<ChildStdin>,
}

impl Handoff {
    pub fn commit(mut self) -> io::Result<()> {
        let mut input = self.input.take().ok_or_else(|| io::Error::other("the restart helper closed its input"))?;
        input.write_all(b"restart\n")
    }
}

impl Drop for Handoff {
    fn drop(&mut self) {
        // EOF cancels the helper if shutdown failed. Reap it on the error path.
        if self.input.take().is_some() {
            let _ = self.child.wait();
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};

    use super::*;

    fn executable(dir: &Path) -> PathBuf {
        let installed = dir.join("installed image.AppImage");
        std::fs::write(
            &installed,
            "#!/bin/sh\nread -r unused && exit 1\nprintf '%s\\n' \"$@\" > \"$(dirname \"$0\")/started\"\n",
        )
        .expect("image stub");
        std::fs::set_permissions(&installed, std::fs::Permissions::from_mode(0o755)).expect("mode");
        installed
    }

    #[test]
    fn restart_waits_for_old_resident_opens_stdin_and_keeps_the_installed_path_and_arguments() {
        let dir = tempfile::tempdir().expect("working directory");
        let profile = dir.path().join("copy of profile");
        let args = ["--hidden", "--no-sandbox", "file with spaces"].map(OsString::from);
        let restart = Restart::new(executable(dir.path()), &args, &profile);
        let mut old = Command::new("/bin/sleep").arg("60").spawn().expect("old process");
        let handoff = restart.prepare_for(old.id()).expect("helper");
        let output = dir.path().join("started");
        assert!(!output.exists());
        handoff.commit().expect("commit");
        assert!(!output.exists());
        old.kill().expect("end old process");
        old.wait().expect("reap old process");
        let end = Instant::now() + Duration::from_secs(3);
        while !output.exists() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(
            std::fs::read_to_string(output).expect("was relaunched"),
            format!("--no-sandbox\nfile with spaces\n--user-data-dir={}\n", profile.display())
        );
    }

    #[test]
    fn a_cancelled_or_unlaunchable_handoff_does_not_start_the_new_app() {
        let dir = tempfile::tempdir().expect("working directory");
        let installed = executable(dir.path());
        let restart = Restart::new(installed.clone(), &[], dir.path());
        let socket = dir.path().join("instance.sock");
        drop(restart.prepare(&socket).expect("helper"));
        assert!(!dir.path().join("started").exists());
        let error = restart.prepare(Path::new("/")).err().expect("a socket outside any directory");
        assert_eq!(error.to_string(), "the instance socket has no directory");
        std::fs::remove_file(installed).expect("remove image stub");
        assert!(restart.prepare(&socket).is_err());
        assert!(check_executable(dir.path()).is_err());
        assert!(check_executable(Path::new("relative")).is_err());
    }

    #[test]
    fn cleans_search_paths_that_would_point_inside_the_old_mount() {
        let mount = Path::new("/tmp/.mount_example");
        let input = OsStr::new("/usr/bin:/tmp/.mount_example/usr/bin:/tmp/.mount_example-other");
        assert_eq!(outside_mount(input, mount).expect("paths"), Some("/usr/bin:/tmp/.mount_example-other".into()));
        assert_eq!(outside_mount(mount.as_os_str(), mount).expect("paths"), None);
    }
}
