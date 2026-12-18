//! What the resident process does for each thing that happens: a tray or notification click,
//! the timer's events, and what the window says or does.

use std::path::{Path, PathBuf};
use std::time::Duration;

use life_board_api::services::pomodoro::timer::{State, Status};
use life_board_api::services::pomodoro::{Completion, Event, PomodoroService};
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::broadcast::{self, error::RecvError};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use super::control::{Incoming, Outgoing, PROTOCOL_VERSION};
use super::lifecycle::{self, Decision};
use super::locale::{self, Language};
use super::notification::{Notification, Notifier};
use super::now_ms;
use super::restart::{Handoff, Restart};
use super::shortcut::Shortcut;
use super::sound::Chime;
use super::startup::Startup;
use super::tray::{Action, AppTray, View};
use super::updates::{Checked, Updates};
use super::window::{Closed, Window, WindowEvent};

const POMODORO_ROUTE: &str = "/pomodoro";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flow {
    Continue,
    Quit,
}

pub struct ShellEvents {
    pub actions: UnboundedReceiver<Action>,
    pub timer: broadcast::Receiver<Event>,
    pub window: UnboundedReceiver<WindowEvent>,
}

/// What an update relaunch needs: the installed app and the instance socket to give up.
pub struct Relaunch<'a> {
    pub restart: Option<&'a Restart>,
    pub socket: &'a Path,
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
    #[cfg(feature = "e2e")]
    e2e: Option<super::e2e::Channel>,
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
        Self {
            language,
            timer: pomodoro.state(),
            window,
            pomodoro,
            profile,
            startup,
            chime,
            notifications,
            #[cfg(feature = "e2e")]
            e2e: None,
        }
    }

    #[cfg(feature = "e2e")]
    pub fn set_e2e(&mut self, channel: Option<super::e2e::Channel>) {
        self.e2e = channel;
    }

    #[cfg(feature = "e2e")]
    pub fn close_e2e(&mut self) {
        if let Some(channel) = self.e2e.take() {
            channel.close();
        }
    }

    pub async fn run(
        &mut self,
        tray: &ksni::Handle<AppTray>,
        mut view: View,
        mut events: ShellEvents,
        mut updates: Updates,
        shortcut: &Shortcut,
        relaunch: Relaunch<'_>,
    ) -> std::io::Result<Option<Handoff>> {
        let mut terminate = signal(SignalKind::terminate())?;
        let mut interrupt = signal(SignalKind::interrupt())?;
        let handoff = loop {
            let running = self.timer.status == Status::Running;
            let flow = tokio::select! {
                request = events.actions.recv() => match request {
                    Some(action) => self.action(action).await,
                    None => Flow::Quit,
                },
                event = events.timer.recv() => self.timer_event(event),
                checked = updates.next() => {
                    self.updates_checked(checked);
                    Flow::Continue
                },
                event = events.window.recv() => match event {
                    Some(WindowEvent::Message { generation, message: Incoming::UpdatesCheck { id } }) => {
                        if self.window.current() == Some(generation) && let Some(checked) = updates.request(generation, id) {
                            self.updates_checked(checked);
                        }
                        Flow::Continue
                    }
                    Some(WindowEvent::Message { generation, message: Incoming::Restart { id } }) => {
                        if self.window.current() == Some(generation) {
                            match begin_restart(&relaunch, &self.pomodoro, &mut self.window, generation).await {
                                Ok(handoff) => break Some(handoff),
                                Err(error) => self.window.send(generation, Outgoing::RestartFailed { id, error }.line()),
                            }
                        }
                        Flow::Continue
                    }
                    Some(event) => self.window_event(event, shortcut),
                    None => Flow::Quit,
                },
                e2e_request = next_e2e_request(self) => match e2e_request {
                    #[cfg(feature = "e2e")]
                    Some(request) if matches!(request.command, super::e2e::Command::Restart) => {
                        match self.e2e_restart(&relaunch).await {
                            Ok(handoff) => {
                                let _ = request.reply.send(super::e2e::Reply::ok());
                                break Some(handoff);
                            }
                            Err(error) => {
                                let _ = request.reply.send(super::e2e::Reply::err(error));
                                Flow::Continue
                            }
                        }
                    }
                    #[cfg(feature = "e2e")]
                    Some(request) => self.handle_e2e(request, &view, shortcut, &mut events.timer).await,
                    #[cfg(not(feature = "e2e"))]
                    Some(()) => Flow::Continue,
                    None => Flow::Continue,
                },
                // Redraws the time left; the service completes the phase.
                () = tokio::time::sleep(Duration::from_secs(1)), if running => Flow::Continue,
                _ = terminate.recv() => Flow::Quit,
                _ = interrupt.recv() => Flow::Quit,
            };
            if flow == Flow::Quit {
                break None;
            }
            let next = View::new(&self.timer, now_ms(), self.language);
            if next != view {
                view = next.clone();
                tray.update(|tray| tray.view = next).await;
            }
        };
        Ok(handoff)
    }

    async fn action(&mut self, action: Action) -> Flow {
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

    fn timer_event(&mut self, event: Result<Event, RecvError>) -> Flow {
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
    fn completed(&mut self, completion: Completion) {
        let (title, body) = locale::completion(self.language, completion.phase, &self.timer);
        let sound_file = if completion.sound { self.chime.play().map(ToOwned::to_owned) } else { None };
        // Silent unless the notification service is the one to play the file.
        let silent = sound_file.is_none();
        self.notify(Notification { title, body, route: Some(POMODORO_ROUTE.into()), silent, sound_file });
    }

    fn notify(&mut self, notification: Notification) {
        #[cfg(feature = "e2e")]
        if let Some(channel) = &mut self.e2e {
            channel.record_notification(&notification);
        }
        match &self.notifications {
            Some(queue) => drop(queue.send(notification)),
            None => tracing::warn!("no notification service on the session bus"),
        }
    }

    fn updates_checked(&mut self, checked: Checked) {
        if let Some(generation) = self.window.current() {
            let mut replied = false;
            for (_, id) in checked.requests.iter().filter(|(request_generation, _)| *request_generation == generation) {
                self.window.send(
                    generation,
                    Outgoing::UpdatesChecked { id: Some(*id), history: checked.history.clone(), error: checked.error }
                        .line(),
                );
                replied = true;
            }
            if !replied {
                self.window.send(
                    generation,
                    Outgoing::UpdatesChecked { id: None, history: checked.history, error: checked.error }.line(),
                );
            }
        }
        if let Some(version) = checked.notify {
            self.notify(update_notification(self.language, &version));
        }
    }

    fn window_event(&mut self, event: WindowEvent, shortcut: &Shortcut) -> Flow {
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
            // The main loop handles updates and restart, which also controls the API and socket.
            Incoming::UpdatesCheck { .. } | Incoming::Restart { .. } => {}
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

    #[cfg(feature = "e2e")]
    async fn handle_e2e(
        &mut self,
        request: super::e2e::Request,
        view: &View,
        shortcut: &Shortcut,
        timer_events: &mut broadcast::Receiver<Event>,
    ) -> Flow {
        use super::e2e::{Command as E2eCommand, MenuSnapshot, Reply};
        match request.command {
            E2eCommand::Status => {
                let menu = super::tray::menu_entries(view)
                    .into_iter()
                    .map(|(label, enabled, _)| MenuSnapshot { label, enabled })
                    .collect();
                let response = self
                    .e2e
                    .as_ref()
                    .map(|channel| channel.status(self.window.pid(), self.window.generation(), shortcut.label(), menu))
                    .unwrap_or_else(|| Reply::err("no e2e channel"));
                let _ = request.reply.send(response);
                Flow::Continue
            }
            E2eCommand::MenuClick { label } => {
                let found = super::tray::menu_entries(view)
                    .into_iter()
                    .find(|(item_label, enabled, _)| *enabled && item_label == &label)
                    .and_then(|(_, _, action)| action);
                let Some(action) = found else {
                    let _ = request.reply.send(Reply::err(format!("missing tray action: {label}")));
                    return Flow::Continue;
                };
                let flow = self.action(action).await;
                while let Ok(event) = timer_events.try_recv() {
                    let _ = self.timer_event(Ok(event));
                }
                let _ = request.reply.send(Reply::ok());
                flow
            }
            E2eCommand::NotificationClick { id } => {
                let route = self.e2e.as_ref().and_then(|channel| channel.notification_route(id));
                let Some(route) = route else {
                    let _ = request.reply.send(Reply::err(format!("unknown notification: {id}")));
                    return Flow::Continue;
                };
                let flow = self.action(Action::Open { route, activation_token: None }).await;
                let _ = request.reply.send(Reply::ok());
                flow
            }
            E2eCommand::ShortcutTrigger => {
                let flow = self.action(Action::Capture { activation_token: None }).await;
                let _ = request.reply.send(Reply::ok());
                flow
            }
            E2eCommand::ClockAdvance => {
                if let Err(error) = self.pomodoro.tick().await {
                    let _ = request.reply.send(Reply::err(error.to_string()));
                    return Flow::Continue;
                }
                while let Ok(event) = timer_events.try_recv() {
                    let _ = self.timer_event(Ok(event));
                }
                let _ = request.reply.send(Reply::ok());
                Flow::Continue
            }
            E2eCommand::Restart => Flow::Continue,
        }
    }

    #[cfg(feature = "e2e")]
    async fn e2e_restart(&mut self, relaunch: &Relaunch<'_>) -> Result<Handoff, &'static str> {
        if let Some(generation) = self.window.current() {
            return begin_restart(relaunch, &self.pomodoro, &mut self.window, generation).await;
        }
        let handoff = relaunch.restart.ok_or("installation")?.prepare(relaunch.socket).map_err(|_| "installation")?;
        self.pomodoro.preserve_for_update().await.map_err(|_| "storage")?;
        Ok(handoff)
    }
}

#[cfg(feature = "e2e")]
async fn next_e2e_request(shell: &mut Shell) -> Option<super::e2e::Request> {
    match &mut shell.e2e {
        Some(channel) => channel.next().await,
        None => std::future::pending().await,
    }
}

#[cfg(not(feature = "e2e"))]
async fn next_e2e_request(_shell: &mut Shell) -> Option<()> {
    std::future::pending().await
}

/// Announces a new release; a click opens the updates tab of Settings.
fn update_notification(language: Language, version: &str) -> Notification {
    Notification {
        title: locale::t(language, "notify.updateTitle", &[]),
        body: locale::t(language, "notify.updateBody", &[("version", &version)]),
        route: Some("/settings?tab=updates".into()),
        silent: false,
        sound_file: None,
    }
}

async fn begin_restart(
    relaunch: &Relaunch<'_>,
    pomodoro: &PomodoroService,
    window: &mut Window,
    generation: u64,
) -> Result<Handoff, &'static str> {
    let handoff = relaunch.restart.ok_or("installation")?.prepare(relaunch.socket).map_err(|error| {
        tracing::warn!("preparing the update relaunch failed: {error}");
        "installation"
    })?;
    pomodoro.preserve_for_update().await.map_err(|error| {
        tracing::warn!("saving the timer for update failed: {error}");
        "storage"
    })?;
    if let Err(error) = window.close_for_restart(generation).await {
        tracing::warn!("closing the window for update failed: {error}");
        if let Err(error) = pomodoro.cancel_update().await {
            tracing::warn!("removing the update snapshot failed: {error}");
        }
        return Err("installation");
    }
    Ok(handoff)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn announces_a_release_in_the_chosen_language_and_opens_the_updates_tab() {
        for language in [Language::En, Language::Pt] {
            let notification = update_notification(language, "1.6.0");
            assert_eq!(notification.title, locale::t(language, "notify.updateTitle", &[]));
            assert_eq!(notification.body, locale::t(language, "notify.updateBody", &[("version", &"1.6.0")]));
            assert!(notification.body.contains("1.6.0"));
            assert_eq!(notification.route.as_deref(), Some("/settings?tab=updates"));
            assert!(!notification.silent);
            assert!(notification.sound_file.is_none());
        }
    }
}
