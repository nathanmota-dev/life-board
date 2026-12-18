mod control;
mod icon;
mod instance;
mod lifecycle;
mod locale;
mod notification;
mod profile;
mod secret_key;
mod secret_service;
mod shell;
mod shortcut;
mod sound;
mod startup;
mod tray;
mod window;

use std::error::Error;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use ksni::TrayMethods;
use life_board_api::server::{ServerOptions, start_server};
use life_board_api::services::pomodoro::timer::Status;
use tokio::io::AsyncReadExt;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use self::locale::Language;
use self::notification::Notifier;
use self::profile::Args;
use self::secret_key::{ElectronExporter, OpenError};
use self::secret_service::SecretService;
use self::shell::{Flow, Shell};
use self::shortcut::Shortcut;
use self::sound::Chime;
use self::startup::{Autostart, Startup};
use self::tray::{Action, AppTray, View};
use self::window::Window;

const WINDOW_BINARY: &str = "life-board-window";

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
    let runtime_dir = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is not set.")?);
    let socket = instance::socket_path(&runtime_dir, &profile);
    // Claimed before the key, so two starts never open two dialogs or race to create it.
    let Some(listener) = instance::claim(&socket, args.hidden)? else { return Ok(()) };

    let bus = match zbus::Connection::session().await {
        Ok(connection) => Some(connection),
        Err(error) => {
            tracing::warn!("no session bus for the keyring and notifications: {error}");
            None
        }
    };
    let keyring = SecretService::new(bus.clone());
    let window_binary = std::env::current_exe()?.with_file_name(WINDOW_BINARY);
    let exporter =
        ElectronExporter { binary: window_binary.clone(), profile: profile.clone(), args: args.rest.clone() };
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
    let notifier = match bus {
        Some(connection) => Notifier::new(connection, actions.clone())
            .await
            .inspect_err(|error| tracing::warn!("no notifications: {error}"))
            .ok(),
        None => None,
    };
    let language = locale::load(&profile).unwrap_or_else(Language::of_system);
    let autostart = Autostart::new(
        std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).as_deref(),
        &home,
        std::env::var_os("APPIMAGE").map(PathBuf::from).as_deref(),
        &std::env::current_exe()?,
        &args.rest.iter().map(|arg| arg.to_string_lossy().into_owned()).collect::<Vec<_>>(),
    );
    let startup = Startup::load(&profile, autostart);
    let (window, mut window_events) =
        Window::new(window_binary, server.url.clone(), profile.clone(), args.rest, pomodoro.clone());
    let mut shell =
        Shell::new(language, pomodoro.clone(), profile, startup, Chime::prepare(&runtime_dir), notifier, window);

    let mut view = View::new(&shell.timer, now_ms(), shell.language);
    // The tray host may only show up after login; ksni registers again when it does.
    let tray = AppTray::new(view.clone(), actions.clone()).assume_sni_available(true).spawn().await?;
    tracing::info!("tray ready in {} ms", started.elapsed().as_millis());
    let shortcut = Shortcut::start(language, actions.clone());

    if !args.hidden {
        // The shell may have started this app from a launcher that gave it a token to take the focus.
        shell.window.open(None, std::env::var("XDG_ACTIVATION_TOKEN").ok());
    }
    tokio::spawn(listen(listener, actions));

    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    loop {
        let flow = tokio::select! {
            request = requests.recv() => match request {
                Some(action) => shell.action(action).await,
                None => Flow::Quit,
            },
            event = events.recv() => shell.timer_event(event),
            event = window_events.recv() => match event {
                Some(event) => shell.window_event(event, &shortcut),
                None => Flow::Quit,
            },
            // Redraws the time left; the service completes the phase.
            () = tokio::time::sleep(Duration::from_secs(1)), if shell.timer.status == Status::Running => Flow::Continue,
            _ = terminate.recv() => Flow::Quit,
            _ = interrupt.recv() => Flow::Quit,
        };
        if flow == Flow::Quit {
            break;
        }
        let next = View::new(&shell.timer, now_ms(), shell.language);
        if next != view {
            view = next.clone();
            tray.update(|tray| tray.view = next).await;
        }
    }

    shortcut.close().await;
    shell.window.close().await;
    tray.shutdown().await;
    server.close().await;
    let _ = std::fs::remove_file(socket);
    Ok(())
}

/// Each connection that says `open` opens the window.
async fn listen(listener: tokio::net::UnixListener, actions: UnboundedSender<Action>) {
    while let Ok((mut stream, _)) = listener.accept().await {
        let mut message = [0; 4];
        let read = tokio::time::timeout(Duration::from_secs(1), stream.read_exact(&mut message)).await;
        if matches!(read, Ok(Ok(_))) && &message == b"open" {
            let _ = actions.send(Action::Open { route: None, activation_token: None });
        }
    }
}
