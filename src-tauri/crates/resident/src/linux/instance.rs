//! One resident per profile. A second run asks the first one to open the window.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use tokio::net::UnixListener;

pub fn socket_path(runtime: &Path, profile: &Path) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    profile.hash(&mut hasher);
    runtime.join(format!("life-board-mvp-{:016x}.sock", hasher.finish()))
}

/// `None` when another resident already runs; it was asked to open unless `hidden`.
pub fn claim(socket: &Path, hidden: bool) -> std::io::Result<Option<UnixListener>> {
    if let Ok(mut stream) = std::os::unix::net::UnixStream::connect(socket) {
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

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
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
}
