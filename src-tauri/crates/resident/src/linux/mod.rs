mod icon;
mod instance;
mod notification;
mod profile;
mod secret_key;
mod secret_service;
mod tray;

use std::error::Error;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::process::Stdio;
use std::time::{Duration, Instant};

use ksni::TrayMethods;
use life_board_api::server::{ServerOptions, start_server};
use life_board_api::services::pomodoro::timer::Status;
use life_board_api::services::pomodoro::{Event, PomodoroService, protocol};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use self::profile::Args;
use self::secret_key::{ElectronExporter, OpenError};
use self::secret_service::SecretService;
use self::tray::{Action, AppTray, View};

const WINDOW_BINARY: &str = "life-board-window";
const QUIT_TIMEOUT: Duration = Duration::from_secs(5);

fn now_ms() -> i64 {
    life_board_api::clock::now().timestamp_millis()
}

pub fn main() -> ExitCode {
    let started = Instant::now();
    let _ = tracing_subscriber::fmt().with_writer(std::io::stderr).with_ansi(false).try_init();
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build();
    let result = runtime.map_err(Into::into).and_then(|runtime| runtime.block_on(run(started)));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("{error}");
            ExitCode::FAILURE
        }
    }
}

async fn run(started: Instant) -> Result<(), Box<dyn Error>> {
    let args = Args::parse(std::env::args_os().skip(1));
    let home = std::env::home_dir().ok_or("HOME is not set.")?;
    let config = std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| home.join(".config"), PathBuf::from);
    let profile = profile::prepare(args.profile, &config)?;
    let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is not set.")?;
    let socket = instance::socket_path(Path::new(&runtime_dir), &profile);
    // Claimed before the key, so two starts never open two dialogs or race to create it.
    let Some(listener) = instance::claim(&socket, args.hidden)? else { return Ok(()) };

    let keyring = SecretService::new(match zbus::Connection::session().await {
        Ok(connection) => Some(connection),
        Err(error) => {
            tracing::warn!("no session bus for the keyring: {error}");
            None
        }
    });
    let window_binary = std::env::current_exe()?.with_file_name(WINDOW_BINARY);
    let exporter = ElectronExporter { binary: window_binary, profile: profile.clone(), args: args.rest.clone() };
    let secret_key = match secret_key::open(&profile, &keyring, &exporter).await {
        Ok(secret_key) => secret_key,
        Err(OpenError::Quit) => {
            tracing::info!("quitting: the secret key stays as it is");
            let _ = std::fs::remove_file(socket);
            return Ok(());
        }
        Err(error) => {
            let _ = std::fs::remove_file(socket);
            return Err(error.into());
        }
    };
    let reset_secrets = secret_key.reset_secrets;
    let mut options = ServerOptions::new(&profile, secret_key.into_bytes());
    options.reset_secrets = reset_secrets;
    let server = start_server(options).await?;
    tracing::info!("api ready in {} ms at {}", started.elapsed().as_millis(), server.url);
    if reset_secrets && let Err(error) = secret_key::confirm_reset(&profile) {
        tracing::warn!("clearing the secret reset marker failed: {error}");
    }
    profile::remove_mvp_key(&profile);

    let (actions, mut requests) = unbounded_channel();
    // The API's timer: the same files and behavior as the Electron shell.
    let pomodoro = server.pomodoro.clone();
    let mut events = pomodoro.subscribe();
    let mut timer = pomodoro.state();
    let mut view = View::new(&timer, now_ms());
    // The tray host may only show up after login; ksni registers again when it does.
    let tray = AppTray::new(view.clone(), actions.clone()).assume_sni_available(true).spawn().await?;
    tracing::info!("tray ready in {} ms", started.elapsed().as_millis());

    let mut window =
        Window { url: server.url.clone(), profile, args: args.rest, child: None, pomodoro: pomodoro.clone() };
    if !args.hidden {
        window.open(None);
    }
    tokio::spawn(listen(listener, actions));

    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    loop {
        tokio::select! {
            request = requests.recv() => match request {
                Some(Action::Open { activation_token }) => window.open(activation_token),
                Some(Action::Timer(command)) => {
                    if let Err(error) = pomodoro.dispatch(command).await {
                        tracing::error!("the pomodoro did not answer: {error}");
                    }
                }
                Some(Action::Quit) | None => break,
            },
            event = events.recv() => match event {
                Ok(Event::State(state)) => timer = state,
                Ok(Event::Completed(completion)) => {
                    tokio::spawn(notification::phase_done(zbus::Connection::session(), completion.phase));
                }
                Err(RecvError::Lagged(_)) => timer = pomodoro.state(),
                Err(RecvError::Closed) => break,
            },
            // Redraws the time left; the service completes the phase.
            () = tokio::time::sleep(Duration::from_secs(1)), if timer.status == Status::Running => {}
            _ = terminate.recv() => break,
            _ = interrupt.recv() => break,
        }
        let next = View::new(&timer, now_ms());
        if next != view {
            view = next.clone();
            tray.update(|tray| tray.view = next).await;
        }
    }

    window.close().await;
    tray.shutdown().await;
    server.close().await;
    let _ = std::fs::remove_file(socket);
    Ok(())
}

/// The window controls the timer with the sidecar's pomodoro messages over its stdin and
/// stdout. Anything else it prints passes through to this process's stdout.
fn serve_window(child: &mut Child, pomodoro: PomodoroService) {
    let (Some(stdout), Some(mut stdin)) = (child.stdout.take(), child.stdin.take()) else { return };
    tokio::spawn(async move {
        let mut lines = BufReader::new(stdout).lines();
        protocol::serve(&mut lines, &mut stdin, &pomodoro, std::future::pending(), |line| println!("{line}")).await;
    });
}

/// Each connection that says `open` opens the window.
async fn listen(listener: tokio::net::UnixListener, actions: UnboundedSender<Action>) {
    while let Ok((mut stream, _)) = listener.accept().await {
        let mut message = [0; 4];
        let read = tokio::time::timeout(Duration::from_secs(1), stream.read_exact(&mut message)).await;
        if matches!(read, Ok(Ok(_))) && &message == b"open" {
            let _ = actions.send(Action::Open { activation_token: None });
        }
    }
}

struct Window {
    url: String,
    profile: PathBuf,
    args: Vec<OsString>,
    child: Option<Child>,
    pomodoro: PomodoroService,
}

impl Window {
    /// Starts Electron. If it already runs, its own single-instance lock focuses the window.
    fn open(&mut self, activation_token: Option<String>) {
        let mut child = match self.spawn(activation_token) {
            Ok(child) => child,
            Err(error) => return tracing::error!("opening the window failed: {error}"),
        };
        serve_window(&mut child, self.pomodoro.clone());
        let running = self.child.as_mut().is_some_and(|child| matches!(child.try_wait(), Ok(None)));
        if running {
            tokio::spawn(async move { child.wait().await });
        } else {
            self.child = Some(child);
        }
    }

    fn spawn(&self, activation_token: Option<String>) -> std::io::Result<Child> {
        let mut command = Command::new(std::env::current_exe()?.with_file_name(WINDOW_BINARY));
        command
            .args(&self.args)
            .arg(format!("--user-data-dir={}", self.profile.display()))
            .env("LIFE_BOARD_RESIDENT_URL", &self.url)
            .env_remove("APPIMAGE") // Keeps the updater off.
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        if let Some(token) = activation_token {
            command.env("XDG_ACTIVATION_TOKEN", token);
        }
        command.spawn()
    }

    async fn close(&mut self) {
        let Some(child) = &mut self.child else { return };
        let Some(pid) = child.id().and_then(|id| rustix::process::Pid::from_raw(id.cast_signed())) else { return };
        let _ = rustix::process::kill_process(pid, rustix::process::Signal::TERM);
        if tokio::time::timeout(QUIT_TIMEOUT, child.wait()).await.is_err() {
            let _ = child.kill().await;
        }
    }
}
