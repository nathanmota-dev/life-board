//! Runs the real binary on a private D-Bus, with a shell script in place of Electron.
#![cfg(target_os = "linux")]
#![allow(clippy::expect_used)]

mod fake_secret_service;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use fake_secret_service::FakeSecretService;
use sha2::{Digest, Sha256};
use zbus::blocking::{Connection, connection::Builder};
use zbus::zvariant::{OwnedValue, Value};

const BUS_CONFIG: &str = r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy>
</busconfig>"#;
/// Base64 of the key the fake Electron exports: 32 bytes of 7.
const KEY: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=";
/// Like Electron's single-instance lock, a second launch exits at once. With `--export-secret-key`
/// it plays `desktop/src/secret-key-export.ts`: creates `secret.key.enc` for a new profile and
/// prints the key, or exits with the code in `export-exit`.
const WINDOW_SCRIPT: &str = r#"#!/bin/sh
for arg; do case $arg in --user-data-dir=*) profile=${arg#--user-data-dir=};; esac; done
case " $* " in *" --export-secret-key "*)
  echo "$*" >>"$TEST_DIR/exports"
  [ -f "$TEST_DIR/export-exit" ] && exit "$(cat "$TEST_DIR/export-exit")"
  if [ ! -f "$profile/secret.key.enc" ]; then : >"$profile/secret.key.reset"; echo sealed >"$profile/secret.key.enc"; fi
  reset=false; [ -f "$profile/secret.key.reset" ] && reset=true
  echo "Gtk-Message: not the key"
  echo "{\"type\":\"secret-key\",\"key\":\"BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=\",\"resetSecrets\":$reset}"
  exit 0;;
esac
echo "$LIFE_BOARD_RESIDENT_URL $* token=$XDG_ACTIVATION_TOKEN" >>"$TEST_DIR/windows"
mkdir "$TEST_DIR/window.lock" 2>/dev/null || exit 0
if [ -n "$WINDOW_REQUEST" ]; then
  echo "a log line"
  echo "$WINDOW_REQUEST"
  head -n 3 >"$TEST_DIR/window-messages.tmp" && mv "$TEST_DIR/window-messages.tmp" "$TEST_DIR/window-messages"
fi
exec sleep 60
"#;

type Layout = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);

fn until<T>(what: &str, mut check: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(value) = check() {
            return value;
        }
        assert!(Instant::now() < deadline, "timeout: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A temporary app folder, profile and D-Bus. Everything stops when it is dropped.
struct Desktop {
    dir: tempfile::TempDir,
    bus: Child,
    address: String,
    connection: Connection,
}

impl Desktop {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        let config = dir.path().join("bus.conf");
        std::fs::write(&config, BUS_CONFIG).expect("bus config");
        std::fs::copy(env!("CARGO_BIN_EXE_life-board-app"), dir.path().join("life-board-app")).expect("binary");
        let window = dir.path().join("life-board-window");
        std::fs::write(&window, WINDOW_SCRIPT).expect("window script");
        std::fs::set_permissions(&window, std::fs::Permissions::from_mode(0o755)).expect("executable");
        let mut bus = Command::new("dbus-daemon")
            .args(["--nofork", "--print-address", &format!("--config-file={}", config.display())])
            .stdout(Stdio::piped())
            .spawn()
            .expect("dbus-daemon");
        let mut address = String::new();
        BufReader::new(bus.stdout.take().expect("stdout")).read_line(&mut address).expect("bus address");
        let address = address.trim().to_owned();
        let connection = Builder::address(address.as_str()).expect("address").build().expect("connection");
        Self { dir, bus, address, connection }
    }

    fn profile(&self) -> PathBuf {
        self.dir.path().join("profile")
    }

    fn run(&self, args: &[&str]) -> Child {
        self.run_on(&self.profile(), args)
    }

    fn run_on(&self, profile: &Path, args: &[&str]) -> Child {
        spawn(self.command().arg(format!("--user-data-dir={}", profile.display())).args(args))
    }

    /// The binary with nothing of the real session in reach.
    fn command(&self) -> Command {
        let mut command = Command::new(self.dir.path().join("life-board-app"));
        command
            .env("DBUS_SESSION_BUS_ADDRESS", &self.address)
            .env("HOME", self.dir.path())
            .env("XDG_RUNTIME_DIR", self.dir.path())
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_ACTIVATION_TOKEN")
            .env("TEST_DIR", self.dir.path())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    }

    /// One line per window started: the API's address, then the arguments.
    fn windows(&self) -> Vec<String> {
        self.log("windows")
    }

    /// The arguments of each `--export-secret-key` run.
    fn exports(&self) -> Vec<String> {
        self.log("exports")
    }

    fn log(&self, name: &str) -> Vec<String> {
        let log = std::fs::read_to_string(self.dir.path().join(name)).unwrap_or_default();
        log.lines().map(str::to_owned).collect()
    }

    /// Runs hidden until the tray is up, then quits from it.
    fn start_and_quit(&self) {
        let mut resident = self.run(&["--hidden"]);
        self.click(&resident, "Quit");
        assert!(exit(&mut resident).success());
    }

    fn menu(&self, resident: &Child) -> Option<Vec<(i32, String)>> {
        let name = format!("org.kde.StatusNotifierItem-{}-1", resident.id());
        let body = (0i32, -1i32, Vec::<&str>::new());
        let reply = self
            .connection
            .call_method(Some(name.as_str()), "/MenuBar", Some("com.canonical.dbusmenu"), "GetLayout", &body)
            .ok()?;
        let (_, (_, _, children)): (u32, Layout) = reply.body().deserialize().ok()?;
        let item = |child: OwnedValue| {
            let (id, mut properties, _) = Layout::try_from(child).ok()?;
            Some((id, String::try_from(properties.remove("label")?).ok()?))
        };
        Some(children.into_iter().filter_map(item).collect())
    }

    /// What the desktop shell does right before a click, so the window may take the focus.
    fn give_focus_token(&self, resident: &Child, token: &str) {
        let name = format!("org.kde.StatusNotifierItem-{}-1", resident.id());
        self.connection
            .call_method(
                Some(name.as_str()),
                "/StatusNotifierItem",
                Some("org.kde.StatusNotifierItem"),
                "ProvideXdgActivationToken",
                &token,
            )
            .expect("token");
    }

    fn wait_for_label(&self, resident: &Child, label: &str) -> i32 {
        until(label, || self.menu(resident)?.into_iter().find(|(_, text)| text == label).map(|(id, _)| id))
    }

    fn click(&self, resident: &Child, label: &str) {
        let id = self.wait_for_label(resident, label);
        let name = format!("org.kde.StatusNotifierItem-{}-1", resident.id());
        let body = (id, "clicked", Value::from(0i32), 0u32);
        // Quit may end the process before it answers.
        let _ = self.connection.call_method(
            Some(name.as_str()),
            "/MenuBar",
            Some("com.canonical.dbusmenu"),
            "Event",
            &body,
        );
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        let _ = self.bus.kill();
        let _ = self.bus.wait();
    }
}

/// Another test may fork while this one still holds the copied binary open for writing; the
/// leaked descriptor closes at its exec, so trying again is enough.
fn spawn(command: &mut Command) -> Child {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match command.spawn() {
            Err(error) if error.kind() == std::io::ErrorKind::ExecutableFileBusy && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            result => return result.expect("resident"),
        }
    }
}

fn exit(child: &mut Child) -> ExitStatus {
    until("the process to exit", || child.try_wait().expect("wait"))
}

fn health(url: &str) -> String {
    let address = url.strip_prefix("http://").expect("url");
    let mut stream = std::net::TcpStream::connect(address).expect("API");
    write!(stream, "GET /api/health HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n").expect("request");
    let mut response = String::new();
    stream.read_to_string(&mut response).expect("response");
    response
}

#[test]
fn keeps_the_timer_and_the_api_without_a_window() {
    let desktop = Desktop::new();
    let mut resident = desktop.run(&["--hidden", "--no-sandbox"]);
    desktop.click(&resident, "Start");
    desktop.wait_for_label(&resident, "Focus — 25 min left");
    std::thread::sleep(Duration::from_millis(1100)); // The timer ticks once per second.
    desktop.wait_for_label(&resident, "Focus — 25 min left");
    assert!(desktop.windows().is_empty());

    // A hidden second run does nothing; a normal one opens the window of the first.
    assert!(exit(&mut desktop.run(&["--hidden"])).success());
    assert!(desktop.windows().is_empty());
    assert!(exit(&mut desktop.run(&[])).success());
    let window = until("the window", || desktop.windows().pop());
    let (url, args) = window.split_once(' ').expect("window arguments");
    assert_eq!(args, format!("--no-sandbox --user-data-dir={} token=", desktop.profile().display()));
    assert!(health(url).starts_with("HTTP/1.1 200"));

    desktop.give_focus_token(&resident, "focus-token");
    desktop.click(&resident, "Open Life Board");
    until("the second launch", || (desktop.windows().len() == 2).then_some(()));
    assert!(desktop.windows()[1].ends_with(" token=focus-token"));
    desktop.click(&resident, "Pause");
    desktop.wait_for_label(&resident, "Resume");

    desktop.click(&resident, "Quit");
    assert!(exit(&mut resident).success());
    assert!(std::net::TcpStream::connect(url.trim_start_matches("http://")).is_err());
}

#[test]
fn the_window_controls_the_same_timer_as_the_tray() {
    let desktop = Desktop::new();
    let request = r#"{"type":"pomodoro-dispatch","id":1,"command":{"type":"start"}}"#;
    let mut resident = desktop.command().env("WINDOW_REQUEST", request).spawn().expect("resident");
    let messages =
        until("the window's messages", || std::fs::read_to_string(desktop.dir.path().join("window-messages")).ok());
    let messages: Vec<serde_json::Value> =
        messages.lines().map(|line| serde_json::from_str(line).expect("json line")).collect();
    let summary: Vec<_> =
        messages.iter().map(|message| (message["type"].as_str(), message["state"]["status"].as_str())).collect();
    assert_eq!(
        summary,
        [
            (Some("pomodoro-state"), Some("idle")),
            (Some("pomodoro-reply"), Some("running")),
            (Some("pomodoro-state"), Some("running"))
        ]
    );
    desktop.wait_for_label(&resident, "Pause");
    let saved =
        std::fs::read_to_string(desktop.dir.path().join(".config/life-board-app-mvp/pomodoro.json")).expect("saved");
    assert!(saved.contains(r#""settings":{"focusMinutes":25"#), "{saved}");
    desktop.click(&resident, "Quit");
    assert!(exit(&mut resident).success());
}

#[test]
fn opens_the_window_on_a_normal_start_and_stops_on_sigterm() {
    let desktop = Desktop::new();
    let mut resident = spawn(&mut desktop.command());
    let window = until("the window", || desktop.windows().pop());
    let profile = desktop.dir.path().join(".config/life-board-app-mvp");
    assert!(window.contains(&format!(" --user-data-dir={} ", profile.display())));
    desktop.wait_for_label(&resident, "Quit");
    let pid = rustix::process::Pid::from_child(&resident);
    rustix::process::kill_process(pid, rustix::process::Signal::TERM).expect("SIGTERM");
    assert!(exit(&mut resident).success());
}

#[test]
fn stays_in_the_tray_when_the_window_cannot_start() {
    let desktop = Desktop::new();
    let _keyring = FakeSecretService::start(&desktop.address);
    desktop.start_and_quit(); // Keeps a copy of the key, so Electron isn't needed for it.
    std::fs::remove_file(desktop.dir.path().join("life-board-window")).expect("remove the window");
    let mut resident = desktop.run(&[]);
    desktop.click(&resident, "Open Life Board");
    desktop.click(&resident, "Quit");
    assert!(exit(&mut resident).success());
}

#[test]
fn refuses_to_start_on_the_installed_profile() {
    let desktop = Desktop::new();
    let real = desktop.dir.path().join(".config/life-board-app");
    assert!(!exit(&mut desktop.run_on(&real, &["--hidden"])).success());
    assert!(!real.exists());
}

/// The keyring item's secret: the SHA-256 of `secret.key.enc`, then the key.
fn copy_of(profile: &Path) -> Vec<u8> {
    let mut copy = Sha256::digest(std::fs::read(profile.join("secret.key.enc")).expect("key file")).to_vec();
    copy.extend([7; 32]);
    copy
}

#[test]
fn keeps_a_copy_of_the_key_in_the_keyring() {
    let desktop = Desktop::new();
    let keyring = FakeSecretService::start(&desktop.address);
    keyring.store().locked = true; // Locked at login: saving the copy prompts once.

    // A new profile: Electron creates the key, the copy is saved, the reset is confirmed.
    let mut resident = spawn(
        desktop
            .command()
            .arg(format!("--user-data-dir={}", desktop.profile().display()))
            .arg("--hidden")
            .stderr(Stdio::piped()),
    );
    desktop.click(&resident, "Quit");
    assert!(exit(&mut resident).success());
    let mut logs = String::new();
    resident.stderr.take().expect("stderr").read_to_string(&mut logs).expect("logs");
    assert!(logs.contains("asking Electron for the secret key"), "{logs}");
    assert!(!logs.contains(KEY) && !logs.contains("7, 7"), "the key leaked into the logs");

    let profile = desktop.profile().canonicalize().expect("profile");
    assert_eq!(desktop.exports(), [format!("--user-data-dir={} --export-secret-key", profile.display())]);
    assert!(profile.join("secret.key.enc").exists() && profile.join("life-board.db").exists());
    assert!(!profile.join("secret.key.reset").exists());
    {
        let store = keyring.store();
        assert_eq!((store.items.len(), store.prompts), (1, 1));
        assert_eq!(store.items[0].attributes["profile"], profile.to_string_lossy());
        assert_eq!(store.items[0].secret, copy_of(&profile));
    }

    // From the second start on, the copy is enough, even behind the unlock prompt.
    keyring.store().locked = true;
    desktop.start_and_quit();
    assert_eq!(desktop.exports().len(), 1);
    let store = keyring.store();
    assert_eq!((store.reads, store.prompts), (1, 2));
    drop(store);

    // An older version reset the key: the copy is outdated, so Electron exports again.
    std::fs::write(profile.join("secret.key.enc"), "sealed again").expect("reset by 1.5.1");
    desktop.start_and_quit();
    assert_eq!(desktop.exports().len(), 2);
    let store = keyring.store();
    assert_eq!(store.items.len(), 1);
    assert_eq!(store.items[0].secret, copy_of(&profile));
}

#[test]
fn starts_when_the_keyring_prompt_is_dismissed() {
    let desktop = Desktop::new();
    let keyring = FakeSecretService::start(&desktop.address);
    desktop.start_and_quit();
    {
        let mut store = keyring.store();
        store.items.clear();
        (store.locked, store.dismiss) = (true, true);
    }
    desktop.start_and_quit();
    assert_eq!(desktop.exports().len(), 2);
    assert!(keyring.store().items.is_empty());
}

#[test]
fn starts_when_the_keyring_fails() {
    let desktop = Desktop::new();
    let keyring = FakeSecretService::start(&desktop.address);
    desktop.start_and_quit();
    let profile = desktop.profile().canonicalize().expect("profile");
    std::fs::write(profile.join("secret.key.enc"), "sealed again").expect("reset by 1.5.1");

    // Reading works, but closing the session, deleting the outdated copy and saving fail.
    keyring.store().broken = true;
    desktop.start_and_quit();
    // Locked, and the unlock prompt fails.
    keyring.store().locked = true;
    desktop.start_and_quit();

    assert_eq!(desktop.exports().len(), 3);
    let store = keyring.store();
    assert_eq!(store.items.len(), 1);
    assert_ne!(store.items[0].secret, copy_of(&profile));
}

#[test]
fn stops_without_creating_a_key_when_the_export_fails() {
    // The user quit, no keyring, Electron failed, Electron missing.
    for (code, quits) in [(Some("3"), true), (Some("4"), false), (Some("1"), false), (None, false)] {
        let desktop = Desktop::new();
        match code {
            Some(code) => std::fs::write(desktop.dir.path().join("export-exit"), code).expect("exit code"),
            None => std::fs::remove_file(desktop.dir.path().join("life-board-window")).expect("remove the window"),
        }
        assert_eq!(exit(&mut desktop.run(&["--hidden"])).success(), quits, "{code:?}");
        for file in ["secret.key.enc", "secret.key.reset", "life-board.db"] {
            assert!(!desktop.profile().join(file).exists(), "{file} after {code:?}");
        }
        assert!(desktop.windows().is_empty());
    }
}

#[test]
fn removes_the_mvp_key() {
    let desktop = Desktop::new();
    std::fs::create_dir_all(desktop.profile()).expect("profile");
    std::fs::write(desktop.profile().join("mvp.key"), "plain text").expect("MVP key");
    desktop.start_and_quit();
    assert!(!desktop.profile().join("mvp.key").exists());
    assert_eq!(desktop.exports().len(), 1);
}
