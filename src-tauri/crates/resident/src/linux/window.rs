//! The window: Electron (`life-board-window`, next to this binary), which runs only while a
//! window is open. It starts as a child with the control channel on its stdin and stdout; see
//! [`super::control`]. Its own crash or exit never takes the resident process down.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use life_board_api::services::pomodoro::protocol::{self, Message};
use life_board_api::services::pomodoro::{Completion, Event, PomodoroService};
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::broadcast::{self, error::RecvError};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::{oneshot, watch};

use super::control::{self, Incoming, Line, MAX_LINE, Outgoing, Read};
use super::notification::is_allowed_route;

/// How long a window gets to quit before it is killed.
pub const QUIT_TIMEOUT: Duration = Duration::from_secs(5);

/// What happens to the window, for the resident process to act on.
pub enum WindowEvent {
    Message { generation: u64, message: Incoming },
    Exited { generation: u64, status: std::io::Result<ExitStatus> },
}

/// How a window ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closed {
    /// It exited with success: the user closed it, or it was asked to.
    Normally,
    /// Closing the quick capture by itself leaves the tray and shortcut available.
    CaptureOnly,
    /// It crashed, was killed, or was refused for another reason. The tray carries on.
    Crashed,
}

struct Running {
    generation: u64,
    #[cfg(feature = "e2e")]
    pid: Option<u32>,
    writer: UnboundedSender<String>,
    kill: Option<oneshot::Sender<()>>,
    gone: watch::Receiver<bool>,
    /// It is being closed because something is wrong, so its exit is not the user's choice.
    refused: bool,
    /// The last `open` it has not said it got: the route and the activation token.
    unconfirmed: Option<(Option<String>, Option<String>)>,
    unconfirmed_capture: Option<Outgoing>,
    capture_only: bool,
}

pub struct Window {
    binary: PathBuf,
    url: String,
    profile: PathBuf,
    args: Vec<OsString>,
    pomodoro: PomodoroService,
    events: UnboundedSender<WindowEvent>,
    running: Option<Running>,
    generations: u64,
    last_token: Option<String>,
    quit_timeout: Duration,
}

impl Window {
    pub fn new(
        binary: PathBuf,
        url: String,
        profile: PathBuf,
        args: Vec<OsString>,
        pomodoro: PomodoroService,
    ) -> (Self, UnboundedReceiver<WindowEvent>) {
        let (events, receiver) = unbounded_channel();
        let window = Self {
            binary,
            url,
            profile,
            args,
            pomodoro,
            events,
            running: None,
            generations: 0,
            last_token: None,
            quit_timeout: QUIT_TIMEOUT,
        };
        (window, receiver)
    }

    /// Brings the window to the front at `route`. A running one gets the `open` message; otherwise
    /// Electron starts, with the route and the activation token, so it comes up in front.
    pub fn open(&mut self, route: Option<String>, activation_token: Option<String>) {
        let route = route.filter(|route| is_allowed_route(route));
        self.last_token.clone_from(&activation_token);
        // A window that already ended may not have been reported yet: it can't take the message.
        if let Some(running) = self.running.as_mut().filter(|running| !*running.gone.borrow()) {
            let open = Outgoing::Open { route: route.clone(), activation_token: activation_token.clone() };
            if running.writer.send(open.line()).is_ok() {
                running.unconfirmed = Some((route, activation_token));
                return;
            }
        }
        match self.spawn(route.as_deref(), activation_token.as_deref(), true, false) {
            Ok(child) => self.attach(child, false),
            Err(error) => tracing::error!("opening the window failed: {error}"),
        }
    }

    pub fn open_capture(&mut self, activation_token: Option<String>) {
        let open = Outgoing::OpenCapture { activation_token };
        if let Some(running) = self.running.as_mut().filter(|running| !*running.gone.borrow())
            && running.writer.send(open.line()).is_ok()
        {
            running.unconfirmed_capture = Some(open);
            return;
        }
        match self.spawn(None, None, true, true) {
            Ok(child) => {
                self.attach(child, true);
                self.send(self.generations, open.line());
            }
            Err(error) => tracing::error!("opening quick capture failed: {error}"),
        }
    }

    /// The shell refused the focus of a window that was already open. A second launch of
    /// Electron, which carries the activation token, asks the first one for it and exits.
    pub fn focus_again(&self) {
        let Some(token) = &self.last_token else { return };
        match self.spawn(None, Some(token), false, false) {
            Ok(mut child) => {
                tokio::spawn(async move { child.wait().await });
            }
            Err(error) => tracing::warn!("asking for the focus failed: {error}"),
        }
    }

    /// The generation of the live window, if any.
    pub fn current(&self) -> Option<u64> {
        self.running.as_ref().filter(|running| !*running.gone.borrow()).map(|running| running.generation)
    }

    #[cfg(feature = "e2e")]
    pub fn pid(&self) -> Option<u32> {
        self.running.as_ref().filter(|running| !*running.gone.borrow()).and_then(|running| running.pid)
    }

    #[cfg(feature = "e2e")]
    pub fn generation(&self) -> u64 {
        self.generations
    }

    /// Writes `line` to the window of `generation`, if it is still the open one.
    pub fn send(&self, generation: u64, line: String) {
        if let Some(running) = self.running.as_ref().filter(|running| running.generation == generation) {
            let _ = running.writer.send(line);
        }
    }

    /// The window of `generation` got its last `open`.
    pub fn opened(&mut self, generation: u64) {
        if let Some(running) = self.running.as_mut().filter(|running| running.generation == generation) {
            running.unconfirmed = None;
        }
    }

    pub fn capture_opened(&mut self, generation: u64) {
        if let Some(running) = self.running.as_mut().filter(|running| running.generation == generation) {
            running.unconfirmed_capture = None;
        }
    }

    pub fn capture_closed(&mut self, generation: u64) {
        if let Some(running) = self.running.as_mut().filter(|running| running.generation == generation) {
            running.capture_only = true;
        }
    }

    pub fn main_window_opened(&mut self, generation: u64) {
        if let Some(running) = self.running.as_mut().filter(|running| running.generation == generation) {
            running.capture_only = false;
        }
    }

    /// Records that a window ended. `None` for one that was already replaced, or that ended
    /// before it could get an `open`: that one is asked for again, so the click is not lost.
    pub fn exited(&mut self, generation: u64, status: &std::io::Result<ExitStatus>) -> Option<Closed> {
        let running = self.running.take_if(|running| running.generation == generation)?;
        let retry = running.unconfirmed.is_some() || running.unconfirmed_capture.is_some();
        if let Some((route, activation_token)) = running.unconfirmed {
            self.open(route, activation_token);
        }
        if let Some(Outgoing::OpenCapture { activation_token }) = running.unconfirmed_capture {
            self.open_capture(activation_token);
        }
        if retry {
            return None;
        }
        let clean = status.as_ref().is_ok_and(ExitStatus::success) && !running.refused;
        Some(match (clean, running.capture_only) {
            (false, _) => Closed::Crashed,
            (true, true) => Closed::CaptureOnly,
            (true, false) => Closed::Normally,
        })
    }

    /// Asks the window to quit without waiting; it is killed if it takes too long.
    pub fn refuse(&mut self) {
        let timeout = self.quit_timeout;
        let Some(running) = &mut self.running else { return };
        running.refused = true;
        running.unconfirmed = None;
        running.unconfirmed_capture = None;
        let _ = running.writer.send(Outgoing::Quit.line());
        if let Some(kill) = running.kill.take() {
            let mut gone = running.gone.clone();
            tokio::spawn(async move {
                if tokio::time::timeout(timeout, gone.wait_for(|gone| *gone)).await.is_err() {
                    let _ = kill.send(());
                }
            });
        }
    }

    /// Asks the window to quit and waits for it, killing it after [`QUIT_TIMEOUT`].
    pub async fn close(&mut self) {
        let Some(mut running) = self.running.take() else { return };
        let timeout = self.quit_timeout;
        let _ = running.writer.send(Outgoing::Quit.line());
        if tokio::time::timeout(timeout, running.gone.wait_for(|gone| *gone)).await.is_err() {
            if let Some(kill) = running.kill.take() {
                let _ = kill.send(());
            }
            let _ = tokio::time::timeout(timeout, running.gone.wait_for(|gone| *gone)).await;
        }
    }

    /// Updates require a clean handoff. Leave a window that refuses to quit running.
    pub async fn close_for_restart(&mut self, generation: u64) -> std::io::Result<()> {
        let running = self
            .running
            .as_mut()
            .filter(|running| running.generation == generation)
            .ok_or_else(|| std::io::Error::other("the window was replaced"))?;
        running.writer.send(Outgoing::Quit.line()).map_err(std::io::Error::other)?;
        tokio::time::timeout(self.quit_timeout, running.gone.wait_for(|gone| *gone))
            .await
            .map_err(std::io::Error::other)?
            .map_err(std::io::Error::other)?;
        self.running = None;
        Ok(())
    }

    fn spawn(
        &self,
        route: Option<&str>,
        activation_token: Option<&str>,
        controlled: bool,
        capture_only: bool,
    ) -> std::io::Result<Child> {
        let channel = if controlled { Stdio::piped } else { Stdio::null };
        let mut command = Command::new(&self.binary);
        command
            .args(&self.args)
            .arg(format!("--user-data-dir={}", self.profile.display()))
            // Without it, a window that became the only one would start a second API.
            .env("LIFE_BOARD_RESIDENT_URL", &self.url)
            .stdin(channel())
            .stdout(channel());
        if let Some(route) = route {
            command.arg(format!("--open-route={route}"));
        }
        if capture_only {
            command.arg("--capture-only");
        }
        match activation_token {
            Some(token) => command.env("XDG_ACTIVATION_TOKEN", token),
            None => command.env_remove("XDG_ACTIVATION_TOKEN"),
        };
        command.spawn()
    }

    fn attach(&mut self, mut child: Child, capture_only: bool) {
        self.generations += 1;
        let generation = self.generations;
        #[cfg(feature = "e2e")]
        let pid = child.id();
        let (writer, lines) = unbounded_channel();
        let (gone_sender, gone) = watch::channel(false);
        let (kill, killed) = oneshot::channel();
        let reader = if let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) {
            // Subscribed and queued here, not in a task: the state is the first line the window gets,
            // and no change can slip in between.
            let events = self.pomodoro.subscribe();
            let _ = writer.send(Message::PomodoroState { state: self.pomodoro.state() }.line());
            tokio::spawn(write_lines(stdin, lines, gone.clone()));
            tokio::spawn(forward_events(events, self.pomodoro.clone(), writer.clone(), gone.clone()));
            let reader = Reader {
                generation,
                pomodoro: self.pomodoro.clone(),
                writer: writer.clone(),
                events: self.events.clone(),
            };
            Some(tokio::spawn(reader.read(stdout)))
        } else {
            None
        };
        tokio::spawn(wait_for_exit(child, killed, generation, self.events.clone(), gone_sender, reader));
        self.running = Some(Running {
            generation,
            #[cfg(feature = "e2e")]
            pid,
            writer,
            kill: Some(kill),
            gone,
            refused: false,
            unconfirmed: None,
            unconfirmed_capture: None,
            capture_only,
        });
    }
}

async fn write_lines(mut stdin: ChildStdin, mut lines: UnboundedReceiver<String>, mut gone: watch::Receiver<bool>) {
    loop {
        let line = tokio::select! {
            line = lines.recv() => line,
            _ = gone.wait_for(|gone| *gone) => None,
        };
        let Some(line) = line else { break };
        if stdin.write_all(line.as_bytes()).await.is_err() || stdin.flush().await.is_err() {
            break;
        }
    }
}

/// Each change of the timer. The sound is the resident process's, so the window is told there
/// is none to play.
async fn forward_events(
    mut events: broadcast::Receiver<Event>,
    pomodoro: PomodoroService,
    writer: UnboundedSender<String>,
    mut gone: watch::Receiver<bool>,
) {
    loop {
        let event = tokio::select! {
            event = events.recv() => event,
            _ = gone.wait_for(|gone| *gone) => break,
        };
        let message = match event {
            Ok(Event::State(state)) => Message::PomodoroState { state },
            Ok(Event::Completed(completion)) => Message::PomodoroCompleted(Completion { sound: false, ..completion }),
            // A window that fell behind only needs the latest state.
            Err(RecvError::Lagged(_)) => Message::PomodoroState { state: pomodoro.state() },
            Err(RecvError::Closed) => break,
        };
        if writer.send(message.line()).is_err() {
            break;
        }
    }
}

struct Reader {
    generation: u64,
    pomodoro: PomodoroService,
    writer: UnboundedSender<String>,
    events: UnboundedSender<WindowEvent>,
}

impl Reader {
    /// The pomodoro requests are answered here; everything else is for the resident process.
    /// Lines that are not messages are logged, without their content, and ignored.
    async fn read(self, stdout: ChildStdout) {
        let mut reader = BufReader::new(stdout);
        loop {
            match control::read_line(&mut reader, MAX_LINE).await {
                Ok(Read::Line(line)) => match control::parse(&line) {
                    Ok(Line::Pomodoro(request)) => {
                        let reply = protocol::answer(&self.pomodoro, request).await;
                        let _ = self.writer.send(reply.line());
                    }
                    Ok(Line::Control(message)) => {
                        let _ = self.events.send(WindowEvent::Message { generation: self.generation, message });
                    }
                    Err(_) => tracing::warn!("ignoring an invalid line of the window"),
                },
                Ok(Read::TooLong) => tracing::warn!("ignoring a line of the window over {MAX_LINE} bytes"),
                Ok(Read::End) | Err(_) => break,
            }
        }
    }
}

async fn wait_for_exit(
    mut child: Child,
    mut kill: oneshot::Receiver<()>,
    generation: u64,
    events: UnboundedSender<WindowEvent>,
    gone: watch::Sender<bool>,
    reader: Option<tokio::task::JoinHandle<()>>,
) {
    let status = tokio::select! {
        status = child.wait() => status,
        Ok(()) = &mut kill => {
            let _ = child.kill().await;
            child.wait().await
        }
    };
    let _ = gone.send(true);
    // A capture acknowledged just before closing must not be opened again.
    if let Some(mut reader) = reader
        && tokio::time::timeout(Duration::from_millis(100), &mut reader).await.is_err()
    {
        reader.abort();
    }
    let _ = events.send(WindowEvent::Exited { generation, status });
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicI64, Ordering};

    use life_board_api::services::pomodoro::timer::Command;

    use super::*;

    /// A shell script in place of Electron. It logs how it was started and each line it gets, and
    /// answers like the window would. `MODE` in `mode` decides what else it does.
    const SCRIPT: &str = r#"#!/bin/sh
echo "$LIFE_BOARD_RESIDENT_URL $* token=$XDG_ACTIVATION_TOKEN appimage=$APPIMAGE" >>"$DIR/starts"
read -r mode <"$DIR/mode" 2>/dev/null
case $mode in
  crash) exit 3;;
  second) exit 0;;
  deaf) while read -r line; do case $line in *'"type":"open"'*) exit 0;; esac; done;;
  noisy)
    echo "not a message"; echo '[1]'; echo '{"type":"unknown"}'
    head -c 70000 /dev/zero | tr '\0' x; echo
    echo '{"type":"hello","version":2}'
    echo '{"type":"pomodoro-dispatch","id":1,"command":{"type":"start"}}';;
esac
while read -r line; do
  echo "$line" >>"$DIR/received"
  case $line in
    *'"type":"open"'*) echo '{"type":"opened"}';;
    *'"type":"open-capture"'*)
      echo '{"type":"capture-opened"}'
      [ "$mode" = close-capture ] && exit 0;;
  esac
  [ "$line" = '{"type":"quit"}' ] && [ "$mode" != stubborn ] && exit 0
done
"#;

    struct Fixture {
        dir: tempfile::TempDir,
        window: Window,
        events: UnboundedReceiver<WindowEvent>,
    }

    impl Fixture {
        async fn new(mode: &str) -> Self {
            let dir = tempfile::tempdir().expect("temp dir");
            let binary = dir.path().join("life-board-window");
            std::fs::write(&binary, SCRIPT.replace("$DIR", &dir.path().display().to_string())).expect("script");
            std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).expect("executable");
            std::fs::write(dir.path().join("mode"), mode).expect("mode");
            let pomodoro = PomodoroService::start(dir.path().join("data"));
            let args = vec![OsString::from("--no-sandbox")];
            let (window, events) =
                Window::new(binary, "http://127.0.0.1:1".into(), dir.path().join("profile"), args, pomodoro);
            Self { dir, window, events }
        }

        /// Starts the window. A test that forks at the same moment may still hold the script open
        /// for writing, which makes the start fail with "text file busy"; try again.
        async fn start(&mut self, route: Option<String>, activation_token: Option<String>) {
            for _ in 0..500 {
                self.window.open(route.clone(), activation_token.clone());
                if self.window.current().is_some() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("the window did not start");
        }

        fn log(&self, name: &str) -> Vec<String> {
            let log = std::fs::read_to_string(self.dir.path().join(name)).unwrap_or_default();
            log.lines().map(str::to_owned).collect()
        }

        async fn until(&self, what: &str, name: &str, count: usize) -> Vec<String> {
            for _ in 0..500 {
                let log = self.log(name);
                if log.len() >= count {
                    return log;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("timeout: {what}");
        }

        async fn next(&mut self) -> WindowEvent {
            tokio::time::timeout(Duration::from_secs(10), self.events.recv()).await.expect("an event").expect("open")
        }
    }

    fn profile(dir: &Path) -> String {
        dir.join("profile").display().to_string()
    }

    #[tokio::test]
    async fn starts_the_window_with_the_api_the_route_and_the_token() {
        let mut fixture = Fixture::new("").await;
        fixture.start(Some("/pomodoro".into()), Some("focus-token".into())).await;
        let starts = fixture.until("the start", "starts", 1).await;
        let expected = format!(
            "http://127.0.0.1:1 --no-sandbox --user-data-dir={} --open-route=/pomodoro token=focus-token appimage=",
            profile(fixture.dir.path())
        );
        assert_eq!(starts, [expected]);
        assert_eq!(fixture.window.current(), Some(1));
    }

    #[tokio::test]
    async fn refuses_a_route_that_is_not_allowed_and_forgets_a_stale_token() {
        let mut fixture = Fixture::new("").await;
        fixture.start(Some("https://evil.example".into()), None).await;
        let starts = fixture.until("the start", "starts", 1).await;
        assert_eq!(
            starts[0],
            format!("http://127.0.0.1:1 --no-sandbox --user-data-dir={} token= appimage=", profile(fixture.dir.path()))
        );
    }

    #[tokio::test]
    async fn an_open_window_gets_the_open_message_instead_of_a_second_one() {
        let mut fixture = Fixture::new("").await;
        fixture.start(None, None).await;
        fixture.until("the start", "starts", 1).await;
        fixture.window.open(Some("/pomodoro".into()), Some("token".into()));
        // The first line the window reads is always the timer's state.
        let received = fixture.until("the message", "received", 2).await;
        assert_eq!(received[1..], [r#"{"type":"open","route":"/pomodoro","activationToken":"token"}"#]);
        assert_eq!(fixture.log("starts").len(), 1);
    }

    #[tokio::test]
    async fn capture_uses_one_child_and_passes_the_token_only_on_the_pipe() {
        let mut fixture = Fixture::new("").await;
        fixture.window.open_capture(Some("first-token".into()));
        fixture.until("capture start", "starts", 1).await;
        fixture.window.open_capture(Some("next-token".into()));
        let starts = fixture.log("starts");
        assert_eq!(starts.len(), 1);
        assert!(starts[0].ends_with("--capture-only token= appimage="));
        let received = fixture.until("capture messages", "received", 3).await;
        assert_eq!(
            received[1..],
            [
                r#"{"type":"open-capture","activationToken":"first-token"}"#,
                r#"{"type":"open-capture","activationToken":"next-token"}"#
            ]
        );
        assert_eq!(fixture.window.current(), Some(1));
        fixture.window.close().await;
    }

    #[tokio::test]
    async fn closing_a_capture_only_child_is_reported_separately() {
        let mut fixture = Fixture::new("close-capture").await;
        fixture.window.open_capture(None);
        let WindowEvent::Message { generation, message: Incoming::CaptureOpened } = fixture.next().await else {
            panic!("expected capture acknowledgment");
        };
        fixture.window.capture_opened(generation);
        let WindowEvent::Exited { generation, status } = fixture.next().await else { panic!("expected exit") };
        assert_eq!(fixture.window.exited(generation, &status), Some(Closed::CaptureOnly));
        assert_eq!(fixture.window.current(), None);
    }

    #[tokio::test]
    async fn the_child_ends_as_capture_only_when_its_last_window_is_the_capture() {
        let mut fixture = Fixture::new("").await;
        fixture.start(None, None).await;
        fixture.until("the state", "received", 1).await;
        fixture.window.capture_closed(7); // Another window's.
        fixture.window.capture_closed(1);
        fixture.window.send(1, Outgoing::Quit.line()); // The user closes it.
        let WindowEvent::Exited { generation, status } = fixture.next().await else { panic!("expected an exit") };
        assert_eq!(fixture.window.exited(generation, &status), Some(Closed::CaptureOnly));
    }

    #[tokio::test]
    async fn a_capture_child_that_opened_the_main_window_ends_normally() {
        let mut fixture = Fixture::new("").await;
        fixture.window.open_capture(None);
        loop {
            match fixture.next().await {
                WindowEvent::Message { generation, message: Incoming::CaptureOpened } => {
                    fixture.window.capture_opened(generation);
                    break;
                }
                WindowEvent::Message { .. } => {}
                WindowEvent::Exited { .. } => panic!("the window ended"),
            }
        }
        fixture.window.main_window_opened(7); // Another window's.
        fixture.window.main_window_opened(1);
        fixture.window.send(1, Outgoing::Quit.line()); // The user closes it.
        let WindowEvent::Exited { generation, status } = fixture.next().await else { panic!("expected an exit") };
        assert_eq!(fixture.window.exited(generation, &status), Some(Closed::Normally));
    }

    #[tokio::test]
    async fn the_window_gets_the_timer_first() {
        let mut fixture = Fixture::new("").await;
        fixture.start(None, None).await;
        let received = fixture.until("the state", "received", 1).await;
        let state: serde_json::Value = serde_json::from_str(&received[0]).expect("json");
        assert_eq!((state["type"].as_str(), state["state"]["status"].as_str()), (Some("pomodoro-state"), Some("idle")));
    }

    #[tokio::test]
    async fn tells_the_window_that_the_sound_is_not_its_to_play() {
        let dir = tempfile::tempdir().expect("temp dir");
        let now = Arc::new(AtomicI64::new(1_800_000_000_000));
        let clock = Arc::clone(&now);
        let pomodoro = PomodoroService::start_with_clock(dir.path(), Arc::new(move || clock.load(Ordering::SeqCst)));
        let _ = pomodoro.update_settings(serde_json::json!({"focusMinutes": 1, "sound": true})).await;
        let (writer, mut lines) = unbounded_channel();
        let (_gone_sender, gone) = watch::channel(false);
        tokio::spawn(forward_events(pomodoro.subscribe(), pomodoro.clone(), writer, gone));
        let _ = pomodoro.dispatch(Command::Start).await;
        let first = lines.recv().await.expect("the state");
        assert!(first.starts_with(r#"{"type":"pomodoro-state""#) && first.contains(r#""status":"running""#), "{first}");

        now.fetch_add(61_000, Ordering::SeqCst);
        let mut seen = Vec::new();
        while !seen.last().is_some_and(|line: &String| line.contains("pomodoro-completed")) {
            seen.push(
                tokio::time::timeout(Duration::from_secs(10), lines.recv()).await.expect("a line").expect("open"),
            );
        }
        let completed: serde_json::Value = serde_json::from_str(seen.last().expect("completion")).expect("json");
        assert_eq!(completed["phase"], "focus");
        assert_eq!(completed["sound"], false, "the resident process plays it");
        pomodoro.stop();
    }

    #[tokio::test]
    async fn answers_the_pomodoro_requests_and_hands_the_rest_to_the_resident_process() {
        let mut fixture = Fixture::new("noisy").await;
        fixture.start(None, None).await;
        // The invalid lines and the one over the limit are skipped; `hello` comes through.
        match fixture.next().await {
            WindowEvent::Message { generation: 1, message: Incoming::Hello { version: 2 } } => {}
            _ => panic!("expected hello"),
        }
        // The first thing the window reads is the state, then the answer to its request.
        let received = fixture.until("the answers", "received", 3).await;
        let types: Vec<_> = received
            .iter()
            .map(|line| {
                serde_json::from_str::<serde_json::Value>(line).expect("json")["type"].as_str().map(str::to_owned)
            })
            .collect();
        assert_eq!(types[0].as_deref(), Some("pomodoro-state"));
        assert!(types.contains(&Some("pomodoro-reply".into())));
    }

    #[tokio::test]
    async fn reports_how_each_window_ended() {
        for (mode, expected) in [("second", Closed::Normally), ("crash", Closed::Crashed)] {
            let mut fixture = Fixture::new(mode).await;
            fixture.start(None, None).await;
            let WindowEvent::Exited { generation, status } = fixture.next().await else { panic!("expected an exit") };
            assert_eq!(fixture.window.exited(generation, &status), Some(expected), "{mode}");
            assert_eq!(fixture.window.current(), None);
            assert_eq!(fixture.window.exited(generation, &status), None, "only once");
        }
    }

    #[tokio::test]
    async fn a_window_that_could_not_start_leaves_nothing_running() {
        let mut fixture = Fixture::new("").await;
        std::fs::remove_file(fixture.dir.path().join("life-board-window")).expect("remove the window");
        fixture.window.open(None, None);
        assert_eq!(fixture.window.current(), None);
        fixture.window.focus_again(); // Without a token it has nothing to do.
        fixture.window.close().await;
    }

    #[tokio::test]
    async fn opens_again_after_the_window_crashed() {
        let mut fixture = Fixture::new("crash").await;
        fixture.start(None, None).await;
        let WindowEvent::Exited { generation, status } = fixture.next().await else { panic!("expected an exit") };
        fixture.window.exited(generation, &status);
        std::fs::write(fixture.dir.path().join("mode"), "").expect("mode");
        fixture.start(None, None).await;
        fixture.until("the second start", "starts", 2).await;
        assert_eq!(fixture.window.current(), Some(2));
        // The first window's late events don't count.
        assert_eq!(fixture.window.exited(1, &Ok(ExitStatus::default())), None);
    }

    #[tokio::test]
    async fn a_confirmed_open_is_not_asked_again() {
        let mut fixture = Fixture::new("").await;
        fixture.start(None, None).await;
        fixture.window.open(Some("/pomodoro".into()), None);
        loop {
            match fixture.next().await {
                WindowEvent::Message { generation: 1, message: Incoming::Opened } => break,
                WindowEvent::Message { .. } => {}
                WindowEvent::Exited { .. } => panic!("the window ended"),
            }
        }
        fixture.window.opened(1);
        fixture.window.opened(7); // Another window's.
        fixture.window.close().await;
        let WindowEvent::Exited { generation, status } = fixture.next().await else { panic!("expected an exit") };
        assert_eq!(fixture.window.exited(generation, &status), None);
        assert_eq!(fixture.log("starts").len(), 1);
    }

    #[tokio::test]
    async fn an_open_that_the_window_never_saw_is_asked_again() {
        let mut fixture = Fixture::new("deaf").await;
        fixture.start(None, None).await;
        fixture.until("the first start", "starts", 1).await;
        std::fs::write(fixture.dir.path().join("mode"), "").expect("mode");
        fixture.window.open(Some("/pomodoro".into()), Some("token".into()));
        // It ends without having said that it got the message; the click is not lost.
        let WindowEvent::Exited { generation, status } = fixture.next().await else { panic!("expected an exit") };
        assert_eq!(fixture.window.exited(generation, &status), None);
        let starts = fixture.until("the second start", "starts", 2).await;
        assert!(starts[1].ends_with(" --open-route=/pomodoro token=token appimage="), "{starts:?}");
        assert_eq!(fixture.window.current(), Some(2));
    }

    #[tokio::test]
    async fn closing_asks_the_window_to_quit() {
        let mut fixture = Fixture::new("").await;
        fixture.start(None, None).await;
        fixture.until("the start", "starts", 1).await;
        fixture.until("the state", "received", 1).await;
        fixture.window.close().await;
        assert_eq!(fixture.log("received")[1..], [r#"{"type":"quit"}"#]);
        assert!(matches!(fixture.next().await, WindowEvent::Exited { .. }));
        fixture.window.close().await; // Nothing left to close.
    }

    #[tokio::test]
    async fn kills_a_window_that_does_not_quit() {
        let mut fixture = Fixture::new("stubborn").await;
        fixture.window.quit_timeout = Duration::from_millis(200);
        fixture.start(None, None).await;
        fixture.until("the start", "starts", 1).await;
        fixture.window.close().await;
        assert!(matches!(fixture.next().await, WindowEvent::Exited { status: Ok(status), .. } if !status.success()));
    }

    #[tokio::test]
    async fn refusing_a_window_closes_it_as_a_crash() {
        let mut fixture = Fixture::new("").await;
        fixture.start(None, None).await;
        fixture.until("the start", "starts", 1).await;
        fixture.window.refuse();
        let WindowEvent::Exited { generation, status } = fixture.next().await else { panic!("expected an exit") };
        assert_eq!(fixture.window.exited(generation, &status), Some(Closed::Crashed));
        fixture.window.refuse(); // Nothing to refuse.
    }

    #[tokio::test]
    async fn a_refused_focus_asks_again_with_a_second_launch() {
        let mut fixture = Fixture::new("").await;
        fixture.start(None, Some("focus-token".into())).await;
        fixture.until("the start", "starts", 1).await;
        std::fs::write(fixture.dir.path().join("mode"), "second").expect("mode");
        fixture.window.focus_again();
        let starts = fixture.until("the second launch", "starts", 2).await;
        assert!(starts[1].ends_with(" token=focus-token appimage="), "{starts:?}");
        assert!(!starts[1].contains("--open-route"));
    }

    #[tokio::test]
    async fn replies_only_to_the_window_that_asked() {
        let mut fixture = Fixture::new("").await;
        fixture.start(None, None).await;
        fixture.until("the start", "starts", 1).await;
        fixture.window.send(2, "wrong\n".into());
        fixture.window.send(1, "right\n".into());
        assert_eq!(fixture.until("the line", "received", 2).await[1..], ["right"]);
    }
}
