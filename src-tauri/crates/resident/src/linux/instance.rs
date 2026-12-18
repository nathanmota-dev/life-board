//! One resident per profile. A second run asks the first one to open the window, and a start
//! refuses to open a profile that an older (1.5.x) Electron process still holds.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

use tokio::net::UnixListener;

const ELECTRON_LOCK: &str = "SingletonLock";
const ELECTRON_SOCKET: &str = "SingletonSocket";

pub fn socket_path(runtime: &Path, profile: &Path) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    profile.hash(&mut hasher);
    runtime.join(format!("life-board-{:016x}.sock", hasher.finish()))
}

/// `None` when another resident already runs; it was asked to open unless `hidden`.
pub fn claim(socket: &Path, hidden: bool) -> std::io::Result<Option<UnixListener>> {
    if let Ok(mut stream) = UnixStream::connect(socket) {
        if !hidden {
            stream.write_all(b"open")?;
        }
        return Ok(None);
    }
    let _ = std::fs::remove_file(socket); // Left behind by a crash.
    let listener = UnixListener::bind(socket)?;
    std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600))?;
    Ok(Some(listener))
}

/// `true` when an older standalone Electron instance holds Chromium's `SingletonLock` on `profile`.
/// Stale locks left behind by a crash (dead or zombie PID, or a closed `SingletonSocket`) return `false`.
pub fn electron_holding_profile(profile: &Path) -> bool {
    electron_lock_active(profile, &local_hostname(), is_process_alive)
}

fn electron_lock_active(profile: &Path, local_host: &str, is_alive: impl Fn(i32) -> bool) -> bool {
    let Ok(target) = std::fs::read_link(profile.join(ELECTRON_LOCK)) else { return false };
    let Some((host, pid)) = parse_lock_target(&target) else { return false };
    if host == local_host {
        if !is_alive(pid) {
            return false;
        }
        return socket_listening(profile).unwrap_or(true);
    }
    socket_listening(profile).unwrap_or(false)
}

fn parse_lock_target(target: &Path) -> Option<(&str, i32)> {
    let (host, pid) = target.to_str()?.rsplit_once('-')?;
    let pid = pid.parse::<i32>().ok().filter(|pid| *pid > 0)?;
    (!host.is_empty()).then_some((host, pid))
}

fn socket_listening(profile: &Path) -> Option<bool> {
    let socket = profile.join(ELECTRON_SOCKET);
    socket.symlink_metadata().ok()?;
    match UnixStream::connect(&socket) {
        Ok(_) => Some(true),
        Err(error) if matches!(error.kind(), ErrorKind::ConnectionRefused | ErrorKind::NotFound) => Some(false),
        Err(_) => Some(true),
    }
}

fn local_hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname").map(|text| text.trim().to_owned()).unwrap_or_default()
}

fn is_process_alive(pid: i32) -> bool {
    let Some(pid_handle) = rustix::process::Pid::from_raw(pid) else { return false };
    if matches!(rustix::process::test_kill_process(pid_handle), Err(rustix::io::Errno::SRCH)) {
        return false;
    }
    // A zombie still answers kill(pid, 0), so reject Z/X states from /proc/<pid>/stat.
    if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat"))
        && let Some(state) = stat.rsplit_once(')').and_then(|(_, rest)| rest.split_whitespace().next())
        && matches!(state, "Z" | "X")
    {
        return false;
    }
    true
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use std::os::unix::net::UnixListener as StdUnixListener;

    use tokio::io::AsyncReadExt;

    use super::*;

    #[tokio::test]
    async fn the_second_run_asks_the_first_to_open() {
        let dir = tempfile::tempdir().expect("temp dir");
        let socket = socket_path(dir.path(), Path::new("/profile"));
        assert_ne!(socket, socket_path(dir.path(), Path::new("/other")));
        let first = claim(&socket, false).expect("claim").expect("first run");
        assert_eq!(std::fs::metadata(&socket).expect("socket").permissions().mode() & 0o777, 0o600);

        for (hidden, expected) in [(false, "open"), (true, "")] {
            assert!(claim(&socket, hidden).expect("claim").is_none());
            let mut message = String::new();
            first.accept().await.expect("connection").0.read_to_string(&mut message).await.expect("message");
            assert_eq!(message, expected);
        }
    }

    #[tokio::test]
    async fn replaces_a_socket_left_by_a_crash() {
        let dir = tempfile::tempdir().expect("temp dir");
        let socket = dir.path().join("resident.sock");
        drop(claim(&socket, false).expect("claim").expect("first run"));
        assert!(socket.exists());
        assert!(claim(&socket, false).expect("claim").is_some());
    }

    #[test]
    fn detects_a_running_older_electron_and_ignores_stale_locks() {
        let dir = tempfile::tempdir().expect("temp dir");
        let host = local_hostname();
        assert!(!host.is_empty());
        assert!(!electron_holding_profile(dir.path()));

        // Active lock held by the current process (alive).
        let lock = dir.path().join(ELECTRON_LOCK);
        std::os::unix::fs::symlink(format!("{host}-{}", std::process::id()), &lock).expect("lock");
        assert!(electron_holding_profile(dir.path()));

        // Active lock with a live SingletonSocket.
        let backing = dir.path().join("backing.sock");
        let listener = StdUnixListener::bind(&backing).expect("listener");
        let socket_link = dir.path().join(ELECTRON_SOCKET);
        std::os::unix::fs::symlink(&backing, &socket_link).expect("socket link");
        assert!(electron_holding_profile(dir.path()));

        // Stale SingletonSocket (crashed Electron whose PID was reused).
        drop(listener);
        assert!(!electron_holding_profile(dir.path()));

        // Dangling SingletonSocket symlink is also stale.
        std::fs::remove_file(&backing).expect("remove backing");
        assert!(!electron_holding_profile(dir.path()));
        std::fs::remove_file(&socket_link).expect("remove socket link");

        // Stale lock pointing to a dead PID.
        let mut child = std::process::Command::new("/bin/true").spawn().expect("short process");
        let dead_pid = child.id();
        let _ = child.wait().expect("reap");
        std::fs::remove_file(&lock).expect("remove lock");
        std::os::unix::fs::symlink(format!("{host}-{dead_pid}"), &lock).expect("dead lock");
        assert!(!electron_holding_profile(dir.path()));

        // Hostname with a hyphen still parses the trailing PID.
        assert_eq!(parse_lock_target(Path::new("my-workstation-42")), Some(("my-workstation", 42)));
        assert_eq!(parse_lock_target(Path::new("-42")), None);
        assert_eq!(parse_lock_target(Path::new("host-0")), None);
        assert_eq!(parse_lock_target(Path::new("host-abc")), None);

        // Lock from another host without a live socket is ignored.
        std::fs::remove_file(&lock).expect("remove lock");
        std::os::unix::fs::symlink("other-host-1234", &lock).expect("foreign lock");
        assert!(!electron_lock_active(dir.path(), &host, |_| true));
    }
}
