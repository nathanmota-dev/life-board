//! Desktop notifications through `org.freedesktop.Notifications`, with the limits and the
//! routes of `desktop/src/notifications.ts`. A click opens the route in the window, starting
//! Electron if needed, with the activation token the shell gave for it.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use futures_lite::StreamExt;
use tokio::sync::mpsc::UnboundedSender;
use zbus::message::Type;
use zbus::zvariant::Value;
use zbus::{Connection, MatchRule, MessageStream};

use super::tray::Action;

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const APP_NAME: &str = "Life Board";
const APP_ICON: &str = "life-board-app";
const DESKTOP_ENTRY: &str = "life-board-app";
/// The action that a click on the notification itself invokes.
const DEFAULT_ACTION: &str = "default";
const TITLE_LIMIT: usize = 120;
const BODY_LIMIT: usize = 400;
/// How many notifications are remembered for their click. The oldest are forgotten first.
const REMEMBERED: usize = 64;

/// The routes of the window that a notification may open: `ROUTE_PATTERN` and the updates tab.
pub fn is_allowed_route(route: &str) -> bool {
    let simple = route.strip_prefix('/').is_some_and(|rest| {
        rest.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-' || byte == b'/')
    });
    simple || route == "/settings?tab=updates"
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    pub title: String,
    pub body: String,
    pub route: Option<String>,
    pub silent: bool,
    /// For a notification service that plays the sound itself.
    pub sound_file: Option<PathBuf>,
}

impl Notification {
    /// What the window asked for, with the limits applied; `None` without a title.
    pub fn from_window(title: &str, body: Option<&str>, route: Option<&str>, silent: bool) -> Option<Self> {
        if title.trim().is_empty() {
            return None;
        }
        Some(Self {
            title: title.chars().take(TITLE_LIMIT).collect(),
            body: body.unwrap_or_default().chars().take(BODY_LIMIT).collect(),
            route: route.filter(|route| is_allowed_route(route)).map(str::to_owned),
            silent,
            sound_file: None,
        })
    }
}

/// The notifications that can still be clicked, and the tokens the shell gave them.
#[derive(Default)]
struct Shown {
    routes: HashMap<u32, Option<String>>,
    order: VecDeque<u32>,
    tokens: HashMap<u32, String>,
}

impl Shown {
    fn remember(&mut self, id: u32, route: Option<String>) {
        if self.routes.insert(id, route).is_none() {
            self.order.push_back(id);
        }
        while self.order.len() > REMEMBERED {
            if let Some(oldest) = self.order.pop_front() {
                self.forget(oldest);
            }
        }
    }

    fn forget(&mut self, id: u32) {
        self.routes.remove(&id);
        self.tokens.remove(&id);
        self.order.retain(|candidate| *candidate != id);
    }
}

#[derive(Clone)]
pub struct Notifier {
    connection: Connection,
    shown: Arc<Mutex<Shown>>,
}

impl Notifier {
    /// Listens for the clicks of the notifications it shows; each one becomes an [`Action::Open`].
    pub async fn new(connection: Connection, actions: UnboundedSender<Action>) -> zbus::Result<Self> {
        let rule = MatchRule::builder().msg_type(Type::Signal).interface(NAME)?.path(PATH)?.build();
        let mut signals = MessageStream::for_match_rule(rule, &connection, None).await?;
        let shown = Arc::new(Mutex::new(Shown::default()));
        let listening = Arc::clone(&shown);
        tokio::spawn(async move {
            while let Some(Ok(message)) = signals.next().await {
                let header = message.header();
                let body = message.body();
                let member = header.member().map(|member| member.as_str());
                let mut shown = listening.lock().unwrap_or_else(PoisonError::into_inner);
                match member {
                    Some("ActivationToken") => {
                        if let Ok((id, token)) = body.deserialize::<(u32, String)>()
                            && shown.routes.contains_key(&id)
                        {
                            shown.tokens.insert(id, token);
                        }
                    }
                    Some("ActionInvoked") => {
                        let Ok((id, key)) = body.deserialize::<(u32, String)>() else { continue };
                        if key != DEFAULT_ACTION {
                            continue;
                        }
                        let activation_token = shown.tokens.remove(&id);
                        if let Some(route) = shown.routes.remove(&id) {
                            let _ = actions.send(Action::Open { route, activation_token });
                        }
                    }
                    Some("NotificationClosed") => {
                        if let Ok((id, _reason)) = body.deserialize::<(u32, u32)>() {
                            shown.forget(id);
                        }
                    }
                    _ => {}
                }
            }
        });
        Ok(Self { connection, shown })
    }

    /// Shows it. A missing notification service is only logged.
    pub async fn show(&self, notification: Notification) {
        if let Err(error) = self.send(notification).await {
            tracing::warn!("notification failed: {error}");
        }
    }

    async fn send(&self, notification: Notification) -> zbus::Result<()> {
        let mut hints: HashMap<&str, Value<'_>> = HashMap::from([("desktop-entry", Value::from(DESKTOP_ENTRY))]);
        if notification.silent {
            hints.insert("suppress-sound", Value::from(true));
        }
        if let Some(file) = &notification.sound_file {
            hints.insert("sound-file", Value::from(file.to_string_lossy().into_owned()));
        }
        let actions = [DEFAULT_ACTION, "Open"];
        let body = (
            APP_NAME,
            0u32,
            APP_ICON,
            notification.title.as_str(),
            notification.body.as_str(),
            actions.as_slice(),
            hints,
            -1i32,
        );
        let reply = self.connection.call_method(Some(NAME), PATH, Some(NAME), "Notify", &body).await?;
        let id: u32 = reply.body().deserialize()?;
        self.shown.lock().unwrap_or_else(PoisonError::into_inner).remember(id, notification.route);
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use std::time::Duration;

    use tokio::net::UnixStream;
    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
    use zbus::connection::Builder;
    use zbus::zvariant::OwnedValue;

    use super::*;

    type Call = (String, String, Vec<String>, HashMap<String, OwnedValue>);

    struct Service(UnboundedSender<Call>);

    #[zbus::interface(name = "org.freedesktop.Notifications")]
    impl Service {
        #[allow(clippy::too_many_arguments)]
        fn notify(
            &self,
            _app: &str,
            _replaces: u32,
            _icon: &str,
            summary: String,
            body: String,
            actions: Vec<String>,
            hints: HashMap<String, OwnedValue>,
            _timeout: i32,
        ) -> u32 {
            let _ = self.0.send((summary, body, actions, hints));
            7
        }
    }

    struct Desktop {
        notifier: Notifier,
        service: Connection,
        calls: UnboundedReceiver<Call>,
        clicks: UnboundedReceiver<Action>,
    }

    impl Desktop {
        async fn new() -> Self {
            let (client, server) = UnixStream::pair().expect("socket pair");
            let (sender, calls) = unbounded_channel();
            let service = Builder::unix_stream(server)
                .server(zbus::Guid::generate())
                .expect("server")
                .p2p()
                .serve_at(PATH, Service(sender))
                .expect("service");
            let (service, client) = tokio::join!(service.build(), Builder::unix_stream(client).p2p().build());
            let (actions, clicks) = unbounded_channel();
            let notifier = Notifier::new(client.expect("client"), actions).await.expect("notifier");
            Self { notifier, service: service.expect("service"), calls, clicks }
        }

        async fn emit<B: serde::Serialize + zbus::zvariant::DynamicType>(&self, signal: &str, body: &B) {
            self.service.emit_signal(None::<&str>, PATH, NAME, signal, body).await.expect("signal");
        }

        async fn next_click(&mut self) -> Option<Action> {
            tokio::time::timeout(Duration::from_millis(300), self.clicks.recv()).await.ok().flatten()
        }
    }

    fn notification(route: Option<&str>) -> Notification {
        Notification::from_window("Title", Some("Body"), route, false).expect("notification")
    }

    #[test]
    fn allows_only_the_routes_of_the_window() {
        for route in ["/", "/pomodoro", "/files/board-1", "/settings?tab=updates"] {
            assert!(is_allowed_route(route), "{route}");
        }
        for route in [
            "",
            "pomodoro",
            "/Pomodoro",
            "/a b",
            "/a?b",
            "/settings?tab=other",
            "https://evil.example",
            "/../x",
            "/a_b",
        ] {
            assert!(!is_allowed_route(route), "{route}");
        }
    }

    #[test]
    fn applies_the_limits_of_the_window() {
        let long =
            Notification::from_window(&"t".repeat(300), Some(&"b".repeat(900)), Some("/pomodoro"), true).expect("long");
        assert_eq!(
            (long.title.len(), long.body.len(), long.route.as_deref(), long.silent),
            (120, 400, Some("/pomodoro"), true)
        );
        assert_eq!(Notification::from_window("  ", None, None, false), None);
        let plain = Notification::from_window("Title", None, Some("https://evil.example"), false).expect("plain");
        assert_eq!((plain.body.as_str(), plain.route), ("", None));
        let accents = Notification::from_window(&"ã".repeat(130), None, None, false).expect("accents");
        assert_eq!(accents.title.chars().count(), 120);
    }

    #[tokio::test]
    async fn shows_the_notification_with_its_hints_and_a_default_action() {
        let mut desktop = Desktop::new().await;
        let mut sound = notification(Some("/pomodoro"));
        sound.silent = true;
        sound.sound_file = Some("/run/user/1000/chime.wav".into());
        desktop.notifier.show(sound).await;
        desktop.notifier.show(notification(None)).await;
        let (title, body, actions, hints) = desktop.calls.recv().await.expect("call");
        assert_eq!((title.as_str(), body.as_str(), actions), ("Title", "Body", vec!["default".into(), "Open".into()]));
        assert_eq!(
            String::try_from(hints["desktop-entry"].try_clone().expect("hint")).expect("text"),
            "life-board-app"
        );
        assert_eq!(
            String::try_from(hints["sound-file"].try_clone().expect("hint")).expect("text"),
            "/run/user/1000/chime.wav"
        );
        assert!(bool::try_from(hints["suppress-sound"].try_clone().expect("hint")).expect("flag"));
        let (.., hints) = desktop.calls.recv().await.expect("call");
        assert!(!hints.contains_key("sound-file") && !hints.contains_key("suppress-sound"));
    }

    #[tokio::test]
    async fn a_click_opens_the_route_with_the_activation_token() {
        let mut desktop = Desktop::new().await;
        desktop.notifier.show(notification(Some("/pomodoro"))).await;
        desktop.emit("ActivationToken", &(7u32, "focus-token")).await;
        desktop.emit("ActionInvoked", &(7u32, "default")).await;
        match desktop.next_click().await {
            Some(Action::Open { route, activation_token }) => {
                assert_eq!((route.as_deref(), activation_token.as_deref()), (Some("/pomodoro"), Some("focus-token")));
            }
            _ => panic!("the click did not open the window"),
        }
        // Each notification opens once.
        desktop.emit("ActionInvoked", &(7u32, "default")).await;
        assert!(desktop.next_click().await.is_none());
    }

    #[tokio::test]
    async fn a_click_without_a_route_or_a_token_opens_the_window() {
        let mut desktop = Desktop::new().await;
        desktop.notifier.show(notification(None)).await;
        desktop.emit("ActionInvoked", &(7u32, "default")).await;
        assert!(matches!(desktop.next_click().await, Some(Action::Open { route: None, activation_token: None })));
    }

    #[tokio::test]
    async fn ignores_what_is_not_a_click_on_one_of_its_notifications() {
        let mut desktop = Desktop::new().await;
        desktop.notifier.show(notification(Some("/pomodoro"))).await;
        desktop.emit("ActionInvoked", &(8u32, "default")).await; // Another program's notification.
        desktop.emit("ActionInvoked", &(7u32, "other")).await;
        desktop.emit("ActivationToken", &(8u32, "stray")).await;
        desktop.emit("ActionInvoked", &(7u32, 1u32)).await; // Malformed.
        desktop.emit("NotificationClosed", &(7u32, 2u32)).await; // Dismissed: nothing to open any more.
        desktop.emit("ActionInvoked", &(7u32, "default")).await;
        assert!(desktop.next_click().await.is_none());
        assert!(desktop.notifier.shown.lock().expect("lock").tokens.is_empty());
    }

    #[test]
    fn forgets_the_oldest_notifications_first() {
        let mut shown = Shown::default();
        for id in 0..(REMEMBERED as u32 + 10) {
            shown.remember(id, None);
            shown.tokens.insert(id, "token".into());
        }
        shown.remember(70, Some("/again".into())); // Remembering one again does not count twice.
        assert_eq!((shown.routes.len(), shown.order.len(), shown.tokens.len()), (REMEMBERED, REMEMBERED, REMEMBERED));
        assert!(!shown.routes.contains_key(&0) && shown.routes.contains_key(&10));
    }

    struct Broken;

    #[zbus::interface(name = "org.freedesktop.Notifications")]
    impl Broken {
        #[allow(clippy::too_many_arguments)]
        fn notify(
            &self,
            _app: &str,
            _replaces: u32,
            _icon: &str,
            _summary: &str,
            _body: &str,
            _actions: Vec<String>,
            _hints: HashMap<String, OwnedValue>,
            _timeout: i32,
        ) -> zbus::fdo::Result<u32> {
            Err(zbus::fdo::Error::Failed("no notifications".into()))
        }
    }

    #[tokio::test]
    async fn goes_on_when_the_notification_service_fails() {
        let (client, server) = UnixStream::pair().expect("socket pair");
        let broken = Builder::unix_stream(server)
            .server(zbus::Guid::generate())
            .expect("server")
            .p2p()
            .serve_at(PATH, Broken)
            .expect("service");
        let (broken, client) = tokio::join!(broken.build(), Builder::unix_stream(client).p2p().build());
        let _broken = broken.expect("peer");
        let (actions, _clicks) = unbounded_channel();
        let notifier = Notifier::new(client.expect("client"), actions).await.expect("notifier");
        notifier.show(notification(None)).await;
        assert!(notifier.shown.lock().expect("lock").routes.is_empty());
    }
}
