//! What the resident process does for each thing that happens: a tray or notification click,
//! the timer's events, and what the window says or does.

use std::path::PathBuf;

use life_board_api::services::pomodoro::timer::State;
use life_board_api::services::pomodoro::{Completion, Event, PomodoroService};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

use super::control::{Incoming, Outgoing, PROTOCOL_VERSION};
use super::lifecycle::{self, Decision};
use super::locale::{self, Language};
use super::notification::{Notification, Notifier};
use super::shortcut::Shortcut;
use super::sound::Chime;
use super::startup::Startup;
use super::tray::Action;
use super::window::{Closed, Window, WindowEvent};

const POMODORO_ROUTE: &str = "/pomodoro";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    Continue,
    Quit,
}

pub struct Shell {
    pub language: Language,
    /// The timer as the events told it, for the tray and the completion text.
    pub timer: State,
    pub window: Window,
    pomodoro: PomodoroService,
    profile: PathBuf,
    startup: Startup,
    chime: Chime,
    /// Notifications wait in line, so they appear in the order they were asked for.
    notifications: Option<UnboundedSender<Notification>>,
}

impl Shell {
    pub fn new(
        language: Language,
        pomodoro: PomodoroService,
        profile: PathBuf,
        startup: Startup,
        chime: Chime,
        notifier: Option<Notifier>,
        window: Window,
    ) -> Self {
        let notifications = notifier.map(|notifier| {
            let (queue, mut inbox) = unbounded_channel();
            tokio::spawn(async move {
                while let Some(notification) = inbox.recv().await {
                    notifier.show(notification).await;
                }
            });
            queue
        });
        Self { language, timer: pomodoro.state(), window, pomodoro, profile, startup, chime, notifications }
    }

    pub async fn action(&mut self, action: Action) -> Flow {
        match action {
            Action::Open { route, activation_token } => self.window.open(route, activation_token),
            Action::Capture { activation_token } => self.window.open_capture(activation_token),
            Action::Timer(command) => {
                if let Err(error) = self.pomodoro.dispatch(command).await {
                    tracing::error!("the pomodoro did not answer: {error}");
                }
            }
            Action::Quit => return Flow::Quit,
        }
        Flow::Continue
    }

    pub fn timer_event(&mut self, event: Result<Event, RecvError>) -> Flow {
        match event {
            Ok(Event::State(state)) => self.timer = state,
            Ok(Event::Completed(completion)) => self.completed(completion),
            Err(RecvError::Lagged(_)) => self.timer = self.pomodoro.state(),
            Err(RecvError::Closed) => return Flow::Quit,
        }
        Flow::Continue
    }

    /// The end of a phase: the sound, and a notification that opens the Pomodoro screen. The
    /// sound is played here, so the window never has to be open for it.
    fn completed(&self, completion: Completion) {
        let (title, body) = locale::completion(self.language, completion.phase, &self.timer);
        let sound_file = if completion.sound { self.chime.play().map(ToOwned::to_owned) } else { None };
        // Silent unless the notification service is the one to play the file.
        let silent = sound_file.is_none();
        self.notify(Notification { title, body, route: Some(POMODORO_ROUTE.into()), silent, sound_file });
    }

    fn notify(&self, notification: Notification) {
        match &self.notifications {
            Some(queue) => drop(queue.send(notification)),
            None => tracing::warn!("no notification service on the session bus"),
        }
    }

    pub fn window_event(&mut self, event: WindowEvent, shortcut: &Shortcut) -> Flow {
        match event {
            WindowEvent::Message { generation, message } => self.message(generation, message, shortcut),
            WindowEvent::Exited { generation, status } => {
                match self.window.exited(generation, &status) {
                    None | Some(Closed::CaptureOnly) => {}
                    Some(Closed::Crashed) => tracing::warn!("the window ended unexpectedly: {status:?}"),
                    Some(Closed::Normally) => {
                        let timer = self.pomodoro.state().status;
                        if lifecycle::after_window_closed(self.startup.keep_in_background(), timer) == Decision::Quit {
                            return Flow::Quit;
                        }
                    }
                }
                Flow::Continue
            }
        }
    }

    fn message(&mut self, generation: u64, message: Incoming, shortcut: &Shortcut) -> Flow {
        match message {
            Incoming::Hello { version } if version != PROTOCOL_VERSION => {
                tracing::error!("the window speaks version {version} of the control channel, not {PROTOCOL_VERSION}");
                self.window.refuse();
            }
            Incoming::Hello { .. } => {}
            Incoming::SetLanguage { language } => self.set_language(&language),
            Incoming::NotificationShow { title, body, route, silent } => {
                if let Some(notification) = Notification::from_window(&title, body.as_deref(), route.as_deref(), silent)
                {
                    self.notify(notification);
                }
            }
            Incoming::StartupSettingsGet { id } => {
                let result = self.startup.get();
                self.reply_startup(generation, id, result);
            }
            Incoming::StartupSettingsUpdate { id, patch } => {
                let result = self.startup.update(&patch);
                self.reply_startup(generation, id, result);
            }
            Incoming::GetShortcut { id } => {
                self.window.send(generation, Outgoing::Shortcut { id, label: shortcut.label() }.line());
            }
            Incoming::Opened => self.window.opened(generation),
            Incoming::CaptureOpened => self.window.capture_opened(generation),
            Incoming::CaptureClosed => self.window.capture_closed(generation),
            Incoming::MainWindowOpened => self.window.main_window_opened(generation),
            Incoming::FocusRefused => self.window.focus_again(),
            Incoming::Quit => return Flow::Quit,
        }
        Flow::Continue
    }

    fn set_language(&mut self, language: &str) {
        let Some(language) = Language::parse(language).filter(|language| *language != self.language) else { return };
        self.language = language;
        if let Err(error) = locale::save(&self.profile, language) {
            tracing::warn!("saving the language failed: {error}");
        }
    }

    fn reply_startup(&self, generation: u64, id: u64, result: std::io::Result<super::startup::Settings>) {
        let answer = match result {
            Ok(settings) => Outgoing::StartupSettings { id: Some(id), settings: Some(settings), error: None },
            Err(error) => Outgoing::StartupSettings { id: Some(id), settings: None, error: Some(error.to_string()) },
        };
        self.window.send(generation, answer.line());
    }
}
