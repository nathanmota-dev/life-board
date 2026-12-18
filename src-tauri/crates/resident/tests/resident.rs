//! Runs the real binary on a private D-Bus, with a shell script in place of Electron.
#![cfg(target_os = "linux")]
#![allow(clippy::expect_used)]

mod fake_notifications;
mod fake_secret_service;
mod fake_shortcuts;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use fake_notifications::FakeNotifications;
use fake_secret_service::FakeSecretService;
use fake_shortcuts::FakeShortcuts;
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
/// prints the key, or exits with the code in `export-exit`. As a window, it prints
/// `WINDOW_REQUEST`, logs every line it reads to `received`, and quits when it is told to or when
/// the test asks: `close-window` closes it, `crash-window` kills it, `refuse-focus` makes it
/// say that the shell refused the focus after an `open`. A closed stdin is logged to `events`.
const WINDOW_SCRIPT: &str = r#"#!/bin/bash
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
trap 'rmdir "$TEST_DIR/window.lock"' EXIT
if [ -n "$WINDOW_REQUEST" ]; then
  echo "a log line"
  echo "$WINDOW_REQUEST"
fi
pending=
last_query=
while true; do
  # A read that times out in the middle of a line keeps what it got: put the rest after it.
  if read -r -t 0.05 chunk; then
    line=$pending$chunk; pending=
    echo "$line" >>"$TEST_DIR/received"
    case $line in
      *'"type":"quit"'*) [ -f "$TEST_DIR/refuse-quit" ] || exit 0;;
      *'"type":"open"'*)
        echo '{"type":"opened"}'
        [ -f "$TEST_DIR/refuse-focus" ] && echo '{"type":"focus-refused"}';;
      *'"type":"open-capture"'*) echo '{"type":"capture-opened"}';;
    esac
  elif [ $? -le 128 ]; then
    echo "stdin closed" >>"$TEST_DIR/events"
    exit 0
  else
    pending=$pending$chunk
  fi
  [ -f "$TEST_DIR/close-window" ] && exit 0
  if [ -f "$TEST_DIR/shortcut-query" ]; then
    query=$(cat "$TEST_DIR/shortcut-query")
    if [ -n "$query" ] && [ "$query" != "$last_query" ]; then
      last_query=$query
      echo "$query"
    fi
  fi
  if [ -f "$TEST_DIR/crash-window" ]; then trap - EXIT; rmdir "$TEST_DIR/window.lock"; kill -9 $$; fi
done
"#;

/// Plays the chime like `pw-play`: logs the file it was asked to play.
const PLAYER_SCRIPT: &str = "#!/bin/bash\necho \"$1\" >>\"$TEST_DIR/played\"\n";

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
        // The only programs in reach of the resident process and its windows.
        let bin = dir.path().join("bin");
        std::fs::create_dir(&bin).expect("bin");
        for program in ["mkdir", "rmdir", "cat"] {
            std::os::unix::fs::symlink(format!("/bin/{program}"), bin.join(program)).expect("program");
        }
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
            .env("PATH", self.dir.path().join("bin"))
            .env("LANG", "en_US.UTF-8")
            .env_remove("LC_ALL")
            .env_remove("LC_MESSAGES")
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_ACTIVATION_TOKEN")
            .env_remove("XDG_SESSION_TYPE")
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

    /// The lines the window read from the resident process.
    fn received(&self) -> Vec<String> {
        self.log("received")
    }

    /// The profile that a run without `--user-data-dir` uses.
    fn default_profile(&self) -> PathBuf {
        self.dir.path().join(".config/life-board-app")
    }

    /// Puts a player in `PATH`, so the resident process plays the chime itself.
    fn install_player(&self) {
        let player = self.dir.path().join("bin/pw-play");
        std::fs::write(&player, PLAYER_SCRIPT).expect("player");
        std::fs::set_permissions(&player, std::fs::Permissions::from_mode(0o755)).expect("executable");
    }

    /// A pomodoro that ends in a second and a half, as an update leaves it; `settings` is the
    /// content of the `settings` object of `pomodoro.json`.
    fn finishing_timer(&self, settings: &str) {
        let profile = self.default_profile();
        std::fs::create_dir_all(&profile).expect("profile");
        std::fs::write(profile.join("pomodoro.json"), format!(r#"{{"settings":{settings}}}"#)).expect("settings");
        let snapshot = r#"{"status":"running","phase":"focus","remainingMs":1500,"durationMs":60000}"#;
        std::fs::write(profile.join("pomodoro-update.json"), snapshot).expect("snapshot");
    }

    /// Asks the window to close, like the user does, and waits until it has.
    fn close_window(&self) {
        // A window logs that it started a moment before it takes the lock.
        until("the window to be up", || self.dir.path().join("window.lock").exists().then_some(()));
        std::fs::write(self.dir.path().join("close-window"), "").expect("flag");
        until("the window to close", || (!self.dir.path().join("window.lock").exists()).then_some(()));
        std::fs::remove_file(self.dir.path().join("close-window")).expect("flag");
        // The resident process hears of the exit a moment later.
        std::thread::sleep(Duration::from_millis(150));
    }

    fn socket_exists(&self) -> bool {
        std::fs::read_dir(self.dir.path())
            .expect("temp dir")
            .any(|entry| entry.expect("entry").file_name().to_string_lossy().ends_with(".sock"))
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

fn prepare_update(desktop: &Desktop) -> PathBuf {
    let dir = desktop.dir.path();
    std::fs::create_dir(dir.join("resources")).expect("resources");
    std::fs::write(dir.join("resources/resident-version"), "1.5.1\n").expect("version");
    std::fs::write(dir.join("resources/app-update.yml"), "provider: generic\nurl: https://127.0.0.1:1\n")
        .expect("packaged fixture feed");
    let profile = desktop.profile();
    std::fs::create_dir(&profile).expect("profile");
    // The installed feed isn't due yet, and this test shouldn't access the network.
    std::fs::write(profile.join("updates.json"), r#"{"nextCheck":6000000000000}"#).expect("history");
    let image = dir.join("installed Life Board.AppImage");
    let script = r#"#!/bin/bash
read -r unused && exit 1
[[ -z $APPIMAGE && -z $APPDIR && -z $LIFE_BOARD_RESIDENT_URL ]] || exit 2
[[ ! -d $TEST_DIR/window.lock ]] || exit 3
compgen -G "$TEST_DIR/life-board-*.sock" >/dev/null && exit 4
printf '%s\n' "$@" >"$TEST_DIR/relaunch-args"
for arg; do case $arg in --user-data-dir=*) profile=${arg#--user-data-dir=};; esac; done
cat "$profile/pomodoro-update.json" >"$TEST_DIR/snapshot-seen-by-new-app"
"#;
    std::fs::write(&image, script).expect("next AppImage");
    std::fs::set_permissions(&image, std::fs::Permissions::from_mode(0o755)).expect("executable");
    image
}

#[test]
fn update_handoff_stops_window_api_and_instance_before_the_installed_image_resumes_the_timer() {
    for (command, expected) in [
        ("", "idle"),
        (r#"{"type":"pomodoro-dispatch","id":2,"command":{"type":"start"}}"#, "running"),
        (
            concat!(
                r#"{"type":"pomodoro-dispatch","id":2,"command":{"type":"start"}}"#,
                "\n",
                r#"{"type":"pomodoro-dispatch","id":3,"command":{"type":"pause"}}"#
            ),
            "paused",
        ),
    ] {
        let desktop = Desktop::new();
        let image = prepare_update(&desktop);
        let profile = format!("--user-data-dir={}", desktop.profile().display());
        let request = format!("{command}\n{}", r#"{"type":"restart","id":1}"#);
        let mut resident = spawn(
            desktop
                .command()
                .env("APPIMAGE", &image)
                .env("APPDIR", desktop.dir.path())
                // A working directory inside the old mount is not kept for the new app.
                .env("OWD", desktop.dir.path())
                .env("WINDOW_REQUEST", request)
                .args(["--hidden", "--no-sandbox", &profile]),
        );
        desktop.click(&resident, "Open Life Board");
        let first = until("the old window", || desktop.windows().first().cloned());
        assert!(exit(&mut resident).success());
        let (url, _) = first.split_once(' ').expect("API URL");
        assert!(std::net::TcpStream::connect(url.strip_prefix("http://").expect("address")).is_err());

        let installed = until("the snapshot read by the new app", || {
            let contents = std::fs::read_to_string(desktop.dir.path().join("snapshot-seen-by-new-app")).ok()?;
            serde_json::from_str::<serde_json::Value>(&contents).ok()
        });
        assert_eq!(installed["status"].as_str(), Some(expected));
        assert_eq!(desktop.log("relaunch-args"), ["--no-sandbox", &profile]);
    }
}

#[test]
fn snapshot_or_shutdown_failure_keeps_the_old_window_and_api_running() {
    for (failure, error) in [("path", "installation"), ("snapshot", "storage"), ("close", "installation")] {
        let desktop = Desktop::new();
        let image = prepare_update(&desktop);
        let snapshot = desktop.profile().join("pomodoro-update.json");
        let flag = desktop.dir.path().join("refuse-quit");
        match failure {
            "path" => std::fs::remove_file(&image).expect("remove installed path"),
            "snapshot" => std::fs::create_dir(&snapshot).expect("block snapshot"),
            "close" => std::fs::write(&flag, "").expect("the window refuses to quit"),
            _ => unreachable!(),
        }
        let mut resident = spawn(
            desktop
                .command()
                .env("APPIMAGE", image)
                .arg(format!("--user-data-dir={}", desktop.profile().display()))
                .env("WINDOW_REQUEST", r#"{"type":"restart","id":42}"#),
        );
        let expected = format!(r#"{{"type":"restart-failed","id":42,"error":"{error}"}}"#);
        until("restart failure reported to the open window", || {
            desktop.received().iter().any(|line| line == &expected).then_some(())
        });
        assert!(desktop.dir.path().join("window.lock").exists());
        assert!(desktop.log("relaunch-args").is_empty());
        let first = desktop.windows().remove(0);
        let (url, _) = first.split_once(' ').expect("API URL");
        assert!(health(url).starts_with("HTTP/1.1 200"));
        assert!(!snapshot.is_file());
        if flag.exists() {
            std::fs::remove_file(flag).expect("let the window quit");
        }
        quit(&desktop, &mut resident, "Quit");
    }
}

#[test]
fn answers_the_window_update_checks_with_or_without_an_installation() {
    for (installed, error) in [(false, "metadata"), (true, "network")] {
        let desktop = Desktop::new();
        let mut command = desktop.command();
        if installed {
            // The packaged feed is due later, so only the window's request asks for it.
            command.env("APPIMAGE", prepare_update(&desktop));
        }
        let mut resident = spawn(
            command
                .arg(format!("--user-data-dir={}", desktop.profile().display()))
                .env("WINDOW_REQUEST", r#"{"type":"updates-check","id":5}"#),
        );
        let answer = until("the update check answered to the window", || {
            desktop.received().into_iter().find(|line| line.contains(r#""type":"updates-checked""#))
        });
        let answer: serde_json::Value = serde_json::from_str(&answer).expect("JSON answer");
        assert_eq!(answer["id"], 5);
        assert_eq!(answer["error"], error);
        assert_eq!(answer["history"]["failures"], u8::from(installed));
        quit(&desktop, &mut resident, "Quit");
    }
}

#[test]
fn tells_the_open_window_about_a_scheduled_check() {
    let desktop = Desktop::new();
    let image = prepare_update(&desktop);
    // Due once the window is open: the resident checks on its own and tells the window.
    let due = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("clock").as_millis() + 1500;
    std::fs::write(desktop.profile().join("updates.json"), format!(r#"{{"nextCheck":{due}}}"#)).expect("history");
    let mut resident =
        spawn(desktop.command().env("APPIMAGE", image).arg(format!("--user-data-dir={}", desktop.profile().display())));
    let answer = until("the scheduled check told to the window", || {
        desktop.received().into_iter().find(|line| line.contains(r#""type":"updates-checked""#))
    });
    let answer: serde_json::Value = serde_json::from_str(&answer).expect("JSON answer");
    assert!(answer.get("id").is_none());
    assert_eq!(answer["error"], "network");
    assert_eq!(answer["history"]["failures"], 1);
    quit(&desktop, &mut resident, "Quit");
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

    // A window that is open is told to open, with the token that lets it take the focus.
    desktop.give_focus_token(&resident, "focus-token");
    desktop.click(&resident, "Open Life Board");
    let open = until("the open message", || desktop.received().into_iter().find(|line| line.contains(r#""open""#)));
    assert_eq!(open, r#"{"type":"open","activationToken":"focus-token"}"#);
    assert_eq!(desktop.windows().len(), 1);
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
    let messages = until("the window's messages", || Some(desktop.received()).filter(|lines| lines.len() >= 3));
    let messages: Vec<serde_json::Value> =
        messages.iter().map(|line| serde_json::from_str(line).expect("json line")).collect();
    let summary = |message: &serde_json::Value| {
        (message["type"].as_str().map(str::to_owned), message["state"]["status"].as_str().map(str::to_owned))
    };
    // The state first; then the answer and the change, in either order.
    assert_eq!(summary(&messages[0]), (Some("pomodoro-state".into()), Some("idle".into())));
    let mut then: Vec<_> = messages[1..3].iter().map(summary).collect();
    then.sort();
    assert_eq!(
        then,
        [
            (Some("pomodoro-reply".into()), Some("running".into())),
            (Some("pomodoro-state".into()), Some("running".into()))
        ]
    );
    desktop.wait_for_label(&resident, "Pause");
    let saved =
        std::fs::read_to_string(desktop.dir.path().join(".config/life-board-app/pomodoro.json")).expect("saved");
    assert!(saved.contains(r#""settings":{"focusMinutes":25"#), "{saved}");
    desktop.click(&resident, "Quit");
    assert!(exit(&mut resident).success());
}

#[test]
fn opens_the_window_on_a_normal_start_and_stops_on_sigterm() {
    let desktop = Desktop::new();
    let mut resident = spawn(&mut desktop.command());
    let window = until("the window", || desktop.windows().pop());
    let profile = desktop.dir.path().join(".config/life-board-app");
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
fn refuses_a_profile_held_by_an_older_electron_but_recovers_from_a_stale_lock() {
    let desktop = Desktop::new();
    let notifications = FakeNotifications::start(&desktop.address);
    let real = desktop.default_profile();
    std::fs::create_dir_all(&real).expect("profile");
    let host = std::fs::read_to_string("/proc/sys/kernel/hostname").expect("hostname").trim().to_owned();
    let lock = real.join("SingletonLock");
    std::os::unix::fs::symlink(format!("{host}-{}", std::process::id()), &lock).expect("active lock");

    assert!(!exit(&mut desktop.run_on(&real, &["--hidden"])).success());
    let call = until("conflict notification", || notifications.calls().first().cloned());
    assert_eq!(call.summary, "Life Board is already running");
    assert!(call.body.contains("previous version"));
    assert!(!real.join("life-board.db").exists() && !real.join("secret.key.enc").exists());
    assert!(desktop.windows().is_empty());

    // A stale lock left behind by a crashed 1.5.x does not block the resident process.
    let mut short = Command::new("/bin/true").spawn().expect("short process");
    let dead_pid = short.id();
    let _ = short.wait().expect("reap");
    std::fs::remove_file(&lock).expect("remove active lock");
    std::os::unix::fs::symlink(format!("{host}-{dead_pid}"), &lock).expect("stale lock");

    let mut resident = desktop.run_on(&real, &["--hidden"]);
    desktop.click(&resident, "Quit");
    assert!(exit(&mut resident).success());
    assert!(real.join("life-board.db").exists());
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

fn start_hidden(desktop: &Desktop) -> Child {
    spawn(desktop.command().arg("--hidden"))
}

fn quit(desktop: &Desktop, resident: &mut Child, label: &str) {
    desktop.click(resident, label);
    assert!(exit(resident).success());
}

#[test]
fn the_menu_speaks_the_language_of_settings_and_keeps_it_for_the_next_start() {
    let desktop = Desktop::new();
    let mut resident = desktop
        .command()
        .env("WINDOW_REQUEST", r#"{"type":"set-language","language":"pt"}"#)
        .spawn()
        .expect("resident");
    let labels = until("the menu in Portuguese", || {
        let labels: Vec<_> = desktop.menu(&resident)?.into_iter().map(|(_, label)| label).collect();
        labels.contains(&"Iniciar".to_owned()).then_some(labels)
    });
    assert_eq!(
        labels,
        [
            "Pomodoro — 25:00",
            "Iniciar",
            "Pular para o próximo",
            "Reiniciar timer",
            "Abrir Pomodoro",
            "Abrir Life Board",
            "Sair"
        ]
    );
    quit(&desktop, &mut resident, "Sair");
    let saved = std::fs::read_to_string(desktop.default_profile().join("resident-settings.json")).expect("saved");
    assert_eq!(saved, r#"{"language":"pt"}"#);

    // Right after login there is no window to say it: the saved language is what counts.
    let mut resident = spawn(desktop.command().arg("--hidden").env("LANG", "en_US.UTF-8"));
    desktop.wait_for_label(&resident, "Iniciar");
    assert_eq!(desktop.windows().len(), 1, "no window was needed");
    quit(&desktop, &mut resident, "Sair");
}

#[test]
fn starts_in_the_language_of_the_system_until_settings_say_otherwise() {
    let desktop = Desktop::new();
    let mut resident = spawn(desktop.command().arg("--hidden").env("LANG", "pt_BR.UTF-8"));
    desktop.wait_for_label(&resident, "Abrir Pomodoro");
    quit(&desktop, &mut resident, "Sair");
    assert!(!desktop.default_profile().join("resident-settings.json").exists(), "only Settings saves a language");

    std::fs::write(desktop.default_profile().join("resident-settings.json"), r#"{"language":"en"}"#).expect("settings");
    let mut resident = spawn(desktop.command().arg("--hidden").env("LANG", "pt_BR.UTF-8"));
    desktop.wait_for_label(&resident, "Open Pomodoro");
    quit(&desktop, &mut resident, "Quit");
}

#[test]
fn plays_the_chime_and_opens_pomodoro_from_the_notification_with_no_window() {
    let desktop = Desktop::new();
    let notifications = FakeNotifications::start(&desktop.address);
    desktop.install_player();
    desktop.finishing_timer("{}");
    let mut resident = start_hidden(&desktop);

    let call = until("the notification", || notifications.calls().first().cloned());
    assert_eq!(
        (call.summary.as_str(), call.body.as_str()),
        ("Focus session complete", "Nice work! Ready for the next one?")
    );
    assert_eq!(call.actions, ["default", "Open"]);
    assert_eq!(call.hints["desktop-entry"], "life-board-app");
    // The resident process plays the sound, so the notification stays silent.
    assert_eq!(call.hints["suppress-sound"], "true");
    assert!(!call.hints.contains_key("sound-file"));
    let chime = desktop.dir.path().join("life-board-chime.wav");
    assert_eq!(
        until("the chime", || Some(desktop.log("played")).filter(|lines| !lines.is_empty())),
        [chime.display().to_string()]
    );
    assert!(std::fs::metadata(&chime).expect("the chime").len() > 44);
    assert!(desktop.windows().is_empty());

    // A click starts Electron on the Pomodoro screen, with the token the shell gave.
    notifications.click(call.id, "click-token");
    let window = until("the window", || desktop.windows().pop());
    assert!(window.ends_with(" --open-route=/pomodoro token=click-token"), "{window}");
    assert_eq!(desktop.log("played").len(), 1, "the sound plays once");
    quit(&desktop, &mut resident, "Quit");
}

#[test]
fn speaks_the_notification_in_the_chosen_language() {
    let desktop = Desktop::new();
    let notifications = FakeNotifications::start(&desktop.address);
    desktop.finishing_timer("{}");
    std::fs::write(desktop.default_profile().join("resident-settings.json"), r#"{"language":"pt"}"#).expect("settings");
    let mut resident = start_hidden(&desktop);
    let call = until("the notification", || notifications.calls().first().cloned());
    assert_eq!(
        (call.summary.as_str(), call.body.as_str()),
        ("Sessão de foco concluída", "Bom trabalho! Pronto para a próxima?")
    );
    quit(&desktop, &mut resident, "Sair");
}

#[test]
fn leaves_the_sound_to_the_notification_service_when_no_player_is_installed() {
    let desktop = Desktop::new();
    let notifications = FakeNotifications::start(&desktop.address);
    desktop.finishing_timer("{}");
    let mut resident = start_hidden(&desktop);
    let call = until("the notification", || notifications.calls().first().cloned());
    let chime = desktop.dir.path().join("life-board-chime.wav");
    assert_eq!(call.hints["sound-file"], chime.display().to_string());
    assert!(!call.hints.contains_key("suppress-sound"));
    assert!(chime.exists() && desktop.log("played").is_empty());
    quit(&desktop, &mut resident, "Quit");
}

#[test]
fn stays_silent_when_the_sound_is_off_in_settings() {
    let desktop = Desktop::new();
    let notifications = FakeNotifications::start(&desktop.address);
    desktop.install_player();
    desktop.finishing_timer(r#"{"sound":false}"#);
    let mut resident = start_hidden(&desktop);
    let call = until("the notification", || notifications.calls().first().cloned());
    assert_eq!(call.hints["suppress-sound"], "true");
    assert!(!call.hints.contains_key("sound-file"));
    assert!(desktop.log("played").is_empty());
    quit(&desktop, &mut resident, "Quit");
}

#[test]
fn a_click_brings_an_open_window_to_the_pomodoro_screen_which_has_no_sound_of_its_own() {
    let desktop = Desktop::new();
    let notifications = FakeNotifications::start(&desktop.address);
    desktop.install_player();
    desktop.finishing_timer("{}");
    let mut resident = desktop.command().spawn().expect("resident");
    let call = until("the notification", || notifications.calls().first().cloned());
    // The window is told that the phase ended, and that the sound is not its to play.
    let completed =
        until("the completion", || desktop.received().into_iter().find(|line| line.contains("pomodoro-completed")));
    let completed: serde_json::Value = serde_json::from_str(&completed).expect("json");
    assert_eq!((completed["phase"].as_str(), completed["sound"].as_bool()), (Some("focus"), Some(false)));
    until("the chime", || (desktop.log("played").len() == 1).then_some(()));

    notifications.click(call.id, "click-token");
    let open = until("the open message", || desktop.received().into_iter().find(|line| line.contains(r#""open""#)));
    assert_eq!(open, r#"{"type":"open","route":"/pomodoro","activationToken":"click-token"}"#);
    assert_eq!(desktop.windows().len(), 1);
    quit(&desktop, &mut resident, "Quit");
}

#[test]
fn shows_the_notifications_the_window_asks_for_and_nothing_else() {
    let desktop = Desktop::new();
    let notifications = FakeNotifications::start(&desktop.address);
    let requests = [
        r#"{"type":"notification-show","title":"Update available","body":"Open Settings","route":"/settings?tab=updates"}"#,
        r#"{"type":"notification-show","title":"   "}"#,
        r#"{"type":"notification-show","title":"Elsewhere","route":"https://evil.example"}"#,
    ];
    let mut resident = desktop.command().env("WINDOW_REQUEST", requests.join("\n")).spawn().expect("resident");
    let calls = until("the notifications", || Some(notifications.calls().clone()).filter(|calls| calls.len() == 2));
    assert_eq!((calls[0].summary.as_str(), calls[0].body.as_str()), ("Update available", "Open Settings"));
    assert_eq!(calls[1].summary, "Elsewhere");
    notifications.click(calls[0].id, "t");
    let open = until("the open message", || desktop.received().into_iter().find(|line| line.contains(r#""open""#)));
    assert_eq!(open, r#"{"type":"open","route":"/settings?tab=updates","activationToken":"t"}"#);
    notifications.click(calls[1].id, "t");
    // A route that is not allowed is dropped: the window opens where it was.
    until("the second open", || {
        Some(()).filter(|()| desktop.received().iter().filter(|line| line.contains(r#""open""#)).count() == 2)
    });
    assert_eq!(desktop.received().last().map(String::as_str), Some(r#"{"type":"open","activationToken":"t"}"#));
    quit(&desktop, &mut resident, "Quit");
}

#[test]
fn closing_the_window_ends_the_app_only_when_nothing_needs_it() {
    // Keep in background off and an idle timer: everything ends with the window.
    let desktop = Desktop::new();
    let mut resident = desktop.command().spawn().expect("resident");
    until("the window", || desktop.windows().pop());
    desktop.wait_for_label(&resident, "Quit");
    until("the window to be up", || desktop.dir.path().join("window.lock").exists().then_some(()));
    std::fs::write(desktop.dir.path().join("close-window"), "").expect("flag");
    assert!(exit(&mut resident).success());
    assert!(!desktop.socket_exists());

    // Keep in background on: the tray stays, and opens the window again.
    let desktop = Desktop::new();
    std::fs::create_dir_all(desktop.default_profile()).expect("profile");
    std::fs::write(
        desktop.default_profile().join("startup-settings.json"),
        r#"{"startOnLogin":false,"keepInBackground":true}"#,
    )
    .expect("settings");
    let mut resident = desktop.command().spawn().expect("resident");
    until("the window", || desktop.windows().pop());
    desktop.close_window();
    // A click that comes before the resident process has heard of the exit finds nothing to open,
    // so, like the user, click again until the window is back.
    until("the window again", || {
        desktop.click(&resident, "Open Life Board");
        std::thread::sleep(Duration::from_millis(200));
        (desktop.windows().len() == 2).then_some(())
    });
    quit(&desktop, &mut resident, "Quit");

    // A pomodoro that is running or paused keeps it too.
    for pause in [false, true] {
        let desktop = Desktop::new();
        let mut resident = desktop.command().spawn().expect("resident");
        until("the window", || desktop.windows().pop());
        desktop.click(&resident, "Start");
        if pause {
            desktop.click(&resident, "Pause");
            desktop.wait_for_label(&resident, "Resume");
        } else {
            desktop.wait_for_label(&resident, "Pause");
        }
        desktop.close_window();
        std::thread::sleep(Duration::from_millis(300));
        assert!(resident.try_wait().expect("wait").is_none(), "paused={pause}");
        desktop.click(&resident, "Reset timer");
        desktop.click(&resident, "Quit");
        assert!(exit(&mut resident).success());
    }
}

#[test]
fn the_tray_and_the_timer_survive_a_window_that_crashes() {
    let desktop = Desktop::new();
    let mut resident = desktop.command().spawn().expect("resident");
    until("the window", || desktop.windows().pop());
    desktop.click(&resident, "Start");
    desktop.wait_for_label(&resident, "Pause");
    let flag = desktop.dir.path().join("crash-window");
    std::fs::write(&flag, "").expect("flag");
    until("the crash", || (!desktop.dir.path().join("window.lock").exists()).then_some(()));
    std::fs::remove_file(&flag).expect("flag");
    std::thread::sleep(Duration::from_millis(300));
    assert!(resident.try_wait().expect("wait").is_none());
    desktop.wait_for_label(&resident, "Focus — 25 min left");

    // Open starts it again, and it shows the timer that kept running.
    desktop.click(&resident, "Open Pomodoro");
    until("the window again", || (desktop.windows().len() == 2).then_some(()));
    assert!(desktop.windows()[1].ends_with(" --open-route=/pomodoro token="), "{:?}", desktop.windows());
    let running = until("the running state", || {
        desktop.received().into_iter().find(|line| line.contains(r#""status":"running""#))
    });
    assert!(running.contains("pomodoro-state"));
    quit(&desktop, &mut resident, "Quit");
}

#[test]
fn the_window_closes_when_the_resident_process_dies() {
    let desktop = Desktop::new();
    let resident = desktop.command().spawn().expect("resident");
    until("the window", || desktop.windows().pop());
    desktop.wait_for_label(&resident, "Quit");
    let mut resident = resident;
    resident.kill().expect("killed");
    exit(&mut resident);
    let events = until("the window to notice", || Some(desktop.log("events")).filter(|lines| !lines.is_empty()));
    assert_eq!(events, ["stdin closed"]);
}

#[test]
fn closes_a_window_that_was_built_for_another_version() {
    let desktop = Desktop::new();
    let request = r#"{"type":"hello","version":99}"#;
    let mut resident = desktop.command().env("WINDOW_REQUEST", request).spawn().expect("resident");
    until("the window to be sent away", || desktop.received().into_iter().find(|line| line == r#"{"type":"quit"}"#));
    until("the window to go", || (!desktop.dir.path().join("window.lock").exists()).then_some(()));
    // The tray is still there, and the app does not end because of it.
    std::thread::sleep(Duration::from_millis(300));
    assert!(resident.try_wait().expect("wait").is_none());
    desktop.wait_for_label(&resident, "Quit");
    quit(&desktop, &mut resident, "Quit");

    // The right version is accepted.
    let desktop = Desktop::new();
    let request = r#"{"type":"hello","version":2}"#;
    let mut resident = desktop.command().env("WINDOW_REQUEST", request).spawn().expect("resident");
    until("the state", || desktop.received().first().cloned());
    std::thread::sleep(Duration::from_millis(300));
    assert!(!desktop.received().contains(&r#"{"type":"quit"}"#.to_owned()));
    quit(&desktop, &mut resident, "Quit");
}

#[test]
fn asks_for_the_focus_again_when_the_shell_refuses_it() {
    let desktop = Desktop::new();
    let mut resident = desktop.command().spawn().expect("resident");
    until("the window", || desktop.windows().pop());
    std::fs::write(desktop.dir.path().join("refuse-focus"), "").expect("flag");
    desktop.give_focus_token(&resident, "focus-token");
    desktop.click(&resident, "Open Pomodoro");
    // The second launch, which carries the token, finds the lock taken and exits.
    let second = until("the second launch", || desktop.windows().get(1).cloned());
    assert!(second.ends_with(" token=focus-token") && !second.contains("--open-route"), "{second}");
    quit(&desktop, &mut resident, "Quit");
}

#[test]
fn keeps_the_startup_options_for_the_window() {
    let desktop = Desktop::new();
    let requests = [
        r#"{"type":"startup-settings-get","id":1}"#,
        r#"{"type":"startup-settings-update","id":2,"patch":{"startOnLogin":true,"keepInBackground":true}}"#,
        r#"{"type":"startup-settings-get","id":3}"#,
    ];
    let mut resident = desktop.command().env("WINDOW_REQUEST", requests.join("\n")).spawn().expect("resident");
    let answers = until("the answers", || Some(desktop.received()).filter(|lines| lines.len() >= 4));
    assert_eq!(
        answers[1],
        r#"{"type":"startup-settings","id":1,"settings":{"startOnLogin":false,"keepInBackground":false}}"#
    );
    assert_eq!(
        answers[2],
        r#"{"type":"startup-settings","id":2,"settings":{"startOnLogin":true,"keepInBackground":true}}"#
    );
    assert_eq!(
        answers[3],
        r#"{"type":"startup-settings","id":3,"settings":{"startOnLogin":true,"keepInBackground":true}}"#
    );

    let saved = std::fs::read_to_string(desktop.default_profile().join("startup-settings.json")).expect("saved");
    assert_eq!(saved, r#"{"startOnLogin":true,"keepInBackground":true}"#);
    // The entry that the installed app also writes, in the temporary home.
    let entry = std::fs::read_to_string(desktop.dir.path().join(".config/autostart/dev.nathanmota.lifeboard.desktop"))
        .expect("entry");
    let app = desktop.dir.path().join("life-board-app");
    assert!(entry.contains(&format!("Exec=\"{}\" \"--hidden\"\n", app.display())), "{entry}");
    assert!(entry.contains("Icon=life-board-app\n") && entry.contains("X-GNOME-Autostart-enabled=true\n"));
    quit(&desktop, &mut resident, "Quit");
}

fn wayland(desktop: &Desktop, args: &[&str]) -> Child {
    spawn(
        desktop
            .command()
            .env("XDG_SESSION_TYPE", "wayland")
            .arg(format!("--user-data-dir={}", desktop.profile().display()))
            .args(args),
    )
}

fn shortcut_reply(desktop: &Desktop, id: u64, label: Option<&str>) {
    let request = serde_json::json!({"type": "get-shortcut", "id": id});
    std::fs::write(desktop.dir.path().join("shortcut-query"), request.to_string()).expect("shortcut query");
    let reply = serde_json::json!({"type": "shortcut", "id": id, "label": label});
    until("the shortcut answer", || {
        desktop
            .received()
            .iter()
            .any(|line| serde_json::from_str::<serde_json::Value>(line).ok().as_ref() == Some(&reply))
            .then_some(())
    });
}

#[test]
fn registers_capture_from_the_tray_and_updates_the_label_without_restarting() {
    let desktop = Desktop::new();
    let portal = FakeShortcuts::start(&desktop.address, false, false);
    let mut resident = wayland(&desktop, &["--hidden"]);
    until("the portal to offer the binding", || (portal.calls().len() >= 4).then_some(()));
    assert_eq!(
        portal.calls(),
        ["register dev.nathanmota.lifeboard", "create", "list", "bind capture CTRL+SHIFT+space",]
    );
    portal.activate("unrelated");
    portal.activate("capture");
    portal.activate("capture");
    until("two activations on the child pipe", || {
        (desktop.received().iter().filter(|line| line.contains(r#""type":"open-capture""#)).count() == 2).then_some(())
    });
    let starts = desktop.windows();
    assert_eq!(starts.len(), 1);
    assert!(starts[0].ends_with("--capture-only token="), "{}", starts[0]);
    assert!(desktop.received().iter().any(|line| line == r#"{"type":"open-capture","activationToken":"test-token"}"#));
    shortcut_reply(&desktop, 1, Some("Alt+c"));

    portal.changed("⇧+Ctrl+Space");
    std::thread::sleep(Duration::from_millis(100));
    shortcut_reply(&desktop, 2, Some("⇧+Ctrl+Space"));
    portal.changed("");
    std::thread::sleep(Duration::from_millis(100));
    shortcut_reply(&desktop, 3, None);

    desktop.close_window();
    assert!(resident.try_wait().expect("resident status").is_none());
    portal.activate("capture");
    until("the capture to reopen", || (desktop.windows().len() == 2).then_some(()));
    desktop.click(&resident, "Quit");
    assert!(exit(&mut resident).success());
    assert_eq!(portal.calls().last().map(String::as_str), Some("close"));
}

/// Makes the window send `line`, then waits for the answer to a `get-shortcut` sent after it:
/// the resident process has handled `line` by then.
fn window_says(desktop: &Desktop, id: u64, line: &str) {
    let request = serde_json::json!({"type": "get-shortcut", "id": id});
    std::fs::write(desktop.dir.path().join("shortcut-query"), format!("{line}\n{request}")).expect("query");
    until("the window's message to be handled", || {
        desktop
            .received()
            .iter()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .any(|reply| reply["type"] == "shortcut" && reply["id"] == id)
            .then_some(())
    });
}

#[test]
fn closing_the_capture_keeps_the_app_unless_the_main_window_was_opened_from_it() {
    // Keep in background is off, so only the main window takes the app down with it.
    for (message, ends) in [(r#"{"type":"capture-closed"}"#, false), (r#"{"type":"main-window-opened"}"#, true)] {
        let desktop = Desktop::new();
        let portal = FakeShortcuts::start(&desktop.address, false, false);
        let mut resident = wayland(&desktop, &["--hidden"]);
        until("the portal to offer the binding", || (portal.calls().len() >= 4).then_some(()));
        portal.activate("capture");
        until("the capture", || desktop.received().iter().any(|line| line.contains("open-capture")).then_some(()));
        window_says(&desktop, 1, message);
        desktop.close_window();
        if ends {
            assert!(exit(&mut resident).success(), "{message}");
        } else {
            assert!(resident.try_wait().expect("resident status").is_none(), "{message}");
            desktop.click(&resident, "Quit");
            assert!(exit(&mut resident).success());
        }
    }
}

#[test]
fn skips_the_dialog_for_a_binding_and_opens_capture_beside_the_main_window() {
    let desktop = Desktop::new();
    let portal = FakeShortcuts::start(&desktop.address, true, false);
    let mut resident = wayland(&desktop, &[]);
    until("the portal to list the prior binding", || (portal.calls().len() >= 3).then_some(()));
    until("the main window", || (!desktop.windows().is_empty()).then_some(()));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(portal.calls(), ["register dev.nathanmota.lifeboard", "create", "list"]);

    shortcut_reply(&desktop, 1, Some("⇧+Ctrl+Space"));
    portal.activate("capture");
    until("capture command", || desktop.received().iter().any(|line| line.contains("open-capture")).then_some(()));
    assert_eq!(desktop.windows().len(), 1);
    assert!(!desktop.windows()[0].contains("--capture-only"));

    desktop.click(&resident, "Quit");
    assert!(exit(&mut resident).success());
}

#[test]
fn runs_without_a_shortcut_when_the_portal_is_missing_or_refuses() {
    for have_portal in [false, true] {
        let desktop = Desktop::new();
        let portal = have_portal.then(|| FakeShortcuts::start(&desktop.address, false, true));
        let mut resident = wayland(&desktop, &[]);
        if let Some(portal) = &portal {
            until("the refused binding", || (portal.calls().len() >= 4).then_some(()));
        }
        until("the main window", || (!desktop.windows().is_empty()).then_some(()));
        shortcut_reply(&desktop, 1, None);
        desktop.click(&resident, "Quit");
        assert!(exit(&mut resident).success());
    }
}

struct Xvfb(Child);

impl Drop for Xvfb {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn grabs_the_x11_shortcut_only_when_available_and_releases_it_on_quit() {
    use x11rb::connection::Connection as _;
    use x11rb::protocol::xproto::{ConnectionExt as _, GrabMode, ModMask};
    use x11rb::protocol::xtest::ConnectionExt as _;

    let server = Command::new("Xvfb")
        .args(["-displayfd", "1", "-screen", "0", "800x600x24", "-nolisten", "tcp", "-ac"])
        .stdout(Stdio::piped())
        .spawn();
    let mut server = match server {
        Ok(child) => Xvfb(child),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("Xvfb is unavailable; skipping the live X11 shortcut check");
            return;
        }
        Err(error) => panic!("could not start Xvfb: {error}"),
    };
    let mut display = String::new();
    BufReader::new(server.0.stdout.take().expect("display pipe")).read_line(&mut display).expect("Xvfb display");
    let display = format!(":{}", display.trim());
    let (connection, screen) = x11rb::connect(Some(&display)).expect("Xvfb connection");
    let setup = connection.setup();
    let root = setup.roots[screen].root;
    let min = setup.min_keycode;
    let mapping = connection
        .get_keyboard_mapping(min, setup.max_keycode - min + 1)
        .expect("request keyboard mapping")
        .reply()
        .expect("keyboard mapping");
    let keycode = |symbol| {
        let offset = mapping
            .keysyms
            .chunks_exact(usize::from(mapping.keysyms_per_keycode))
            .position(|syms| syms.contains(&symbol))
            .expect("keysym is mapped");
        min + u8::try_from(offset).expect("keycode offset")
    };
    let space = keycode(0x20);
    let control = keycode(0xffe3);
    let shift = keycode(0xffe1);
    let caps = keycode(0xffe5);
    let num = keycode(0xff7f);
    let chord = ModMask::CONTROL | ModMask::SHIFT;
    let grab = || {
        connection
            .grab_key(false, root, chord, space, GrabMode::ASYNC, GrabMode::ASYNC)
            .expect("request key grab")
            .check()
            .expect("chord is available")
    };
    let desktop = Desktop::new();
    let start = |args: &[&str]| {
        spawn(
            desktop
                .command()
                .env("XDG_SESSION_TYPE", "x11")
                .env("DISPLAY", &display)
                .arg(format!("--user-data-dir={}", desktop.profile().display()))
                .args(args),
        )
    };

    grab();
    let mut resident = start(&[]);
    until("the main window", || (!desktop.windows().is_empty()).then_some(()));
    shortcut_reply(&desktop, 1, None);
    desktop.click(&resident, "Quit");
    assert!(exit(&mut resident).success());
    connection.ungrab_key(space, root, chord).expect("release test grab").check().expect("ungrab");

    std::fs::remove_file(desktop.dir.path().join("shortcut-query")).expect("clear old query");
    let mut resident = start(&[]);
    until("the second main window", || (desktop.windows().len() == 2).then_some(()));
    // Retry the query while the asynchronous X11 connection and grabs complete.
    let mut id = 10;
    until("the X11 binding", || {
        let query = serde_json::json!({"type": "get-shortcut", "id": id});
        std::fs::write(desktop.dir.path().join("shortcut-query"), query.to_string()).expect("query");
        id += 1;
        desktop.received().iter().any(|line| line.contains(r#""label":"Ctrl+Shift+Space""#)).then_some(())
    });

    let keys = [
        (caps, 2),
        (caps, 3),
        (num, 2),
        (num, 3),
        (control, 2),
        (shift, 2),
        (space, 2),
        (space, 3),
        (shift, 3),
        (control, 3),
    ];
    for (key, event) in keys {
        connection.xtest_fake_input(event, key, 0, root, 0, 0, 0).expect("input").check().expect("sent key");
    }
    until("the X11 capture activation", || {
        desktop.received().iter().any(|line| line == r#"{"type":"open-capture"}"#).then_some(())
    });
    desktop.click(&resident, "Quit");
    assert!(exit(&mut resident).success());
    grab();
}
