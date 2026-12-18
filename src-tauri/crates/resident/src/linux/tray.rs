//! The tray icon and the menu of `desktop/src/tray.ts`.

use ksni::menu::StandardItem;
use ksni::{Icon, MenuItem, ToolTip, Tray};
use tokio::sync::mpsc::UnboundedSender;

use life_board_api::services::pomodoro::timer::{Command, Phase, State, Status, remaining_at};

use super::icon;
use super::locale::{Language, phase_name, t};

const FOCUS_COLOR: [u8; 3] = [0xFF, 0x89, 0x2B];
const BREAK_COLOR: [u8; 3] = [0x34, 0xC7, 0x59];
const RING_STEPS: i64 = 60;
const POMODORO_ROUTE: &str = "/pomodoro";

#[derive(Debug, Clone)]
pub enum Action {
    /// Opens the window, at `route` or on its first screen.
    Open {
        route: Option<String>,
        activation_token: Option<String>,
    },
    Capture {
        activation_token: Option<String>,
    },
    Timer(Command),
    Quit,
}

enum Entry {
    Separator,
    Item { label: String, enabled: bool, action: Option<Action> },
}

fn entries(view: &View) -> Vec<Entry> {
    let language = view.language;
    let toggle = match view.status {
        Status::Idle => "tray.start",
        Status::Running => "tray.pause",
        Status::Paused => "tray.resume",
    };
    let item = |key: &str, enabled: bool, action: Action| Entry::Item {
        label: t(language, key, &[]),
        enabled,
        action: Some(action),
    };
    vec![
        Entry::Item { label: view.label.clone(), enabled: false, action: None },
        Entry::Separator,
        item(toggle, true, Action::Timer(Command::Toggle)),
        item("tray.skip", true, Action::Timer(Command::Skip)),
        item("tray.reset", view.status != Status::Idle, Action::Timer(Command::Reset)),
        Entry::Separator,
        item("tray.openPomodoro", true, Action::Open { route: Some(POMODORO_ROUTE.into()), activation_token: None }),
        item("tray.open", true, Action::Open { route: None, activation_token: None }),
        Entry::Separator,
        item("tray.quit", true, Action::Quit),
    ]
}

#[cfg(feature = "e2e")]
pub fn menu_entries(view: &View) -> Vec<(String, bool, Option<Action>)> {
    entries(view)
        .into_iter()
        .filter_map(|entry| match entry {
            Entry::Separator => None,
            Entry::Item { label, enabled, action } => Some((label, enabled, action)),
        })
        .collect()
}

/// What the tray shows of the shared timer. It is republished over D-Bus only when this changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    label: String,
    status: Status,
    phase: Phase,
    step: i64,
    language: Language,
}

impl View {
    /// The labels of `desktop/src/tray.ts`: the menu counts whole minutes while it runs, and
    /// the ring moves in `RING_STEPS` steps.
    pub fn new(timer: &State, now: i64, language: Language) -> Self {
        let remaining = remaining_at(timer, now);
        let seconds = (remaining + 999) / 1000;
        let time = format!("{:02}:{:02}", seconds / 60, seconds % 60);
        let phase = phase_name(language, timer.phase);
        let label = match timer.status {
            Status::Idle => t(language, "tray.idle", &[("time", &time)]),
            Status::Paused => t(language, "tray.paused", &[("phase", &phase), ("time", &time)]),
            Status::Running => {
                t(language, "tray.menuRunning", &[("phase", &phase), ("minutes", &((seconds + 59) / 60))])
            }
        };
        let step = (timer.duration_ms - remaining) * RING_STEPS / timer.duration_ms.max(1);
        Self { label, status: timer.status, phase: timer.phase, step, language }
    }
}

pub struct AppTray {
    pub view: View,
    app_icon: Option<Icon>,
    actions: UnboundedSender<Action>,
}

impl AppTray {
    pub fn new(view: View, actions: UnboundedSender<Action>) -> Self {
        Self { view, app_icon: icon::app(), actions }
    }

    fn open(&mut self, route: Option<&str>) {
        let activation_token = ksni::current_xdg_activation_token();
        let _ = self.actions.send(Action::Open { route: route.map(str::to_owned), activation_token });
    }
}

impl Tray for AppTray {
    const MENU_ON_ACTIVATE: bool = true;

    fn id(&self) -> String {
        "life-board-app".into()
    }

    fn title(&self) -> String {
        "Life Board".into()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        if self.view.status == Status::Idle {
            return self.app_icon.iter().cloned().collect();
        }
        let color = if self.view.phase == Phase::Focus { FOCUS_COLOR } else { BREAK_COLOR };
        let progress = self.view.step as f64 / RING_STEPS as f64;
        vec![icon::ring(progress, color, self.view.status == Status::Paused)]
    }

    fn tool_tip(&self) -> ToolTip {
        let title = if self.view.status == Status::Idle { "Life Board".to_owned() } else { self.view.label.clone() };
        ToolTip { title, ..Default::default() }
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        entries(&self.view)
            .into_iter()
            .map(|entry| match entry {
                Entry::Separator => MenuItem::Separator,
                Entry::Item { label, enabled, action: None } => {
                    StandardItem { label, enabled, ..Default::default() }.into()
                }
                Entry::Item { label, enabled, action: Some(Action::Open { route, .. }) } => {
                    let activate = move |tray: &mut Self| tray.open(route.as_deref());
                    StandardItem { label, enabled, activate: Box::new(activate), ..Default::default() }.into()
                }
                Entry::Item { label, enabled, action: Some(action) } => {
                    let activate = move |tray: &mut Self| drop(tray.actions.send(action.clone()));
                    StandardItem { label, enabled, activate: Box::new(activate), ..Default::default() }.into()
                }
            })
            .collect()
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

    use life_board_api::services::pomodoro::timer::{MINUTE_MS, Settings, apply_command, create_state, empty_day};

    use super::*;

    fn timer(settings: Settings) -> State {
        create_state(settings, empty_day(0), 0)
    }

    fn tray_in(language: Language, commands: &[Command], now: i64) -> (AppTray, UnboundedReceiver<Action>) {
        let timer =
            commands.iter().fold(timer(Settings::default()), |timer, command| apply_command(timer, *command, 0));
        let (actions, requests) = unbounded_channel();
        (AppTray::new(View::new(&timer, now, language), actions), requests)
    }

    fn tray(commands: &[Command], now: i64) -> (AppTray, UnboundedReceiver<Action>) {
        tray_in(Language::En, commands, now)
    }

    fn items(tray: &AppTray) -> Vec<StandardItem<AppTray>> {
        let standard = |item| if let MenuItem::Standard(item) = item { Some(item) } else { None };
        tray.menu().into_iter().filter_map(standard).collect()
    }

    fn labels(tray: &AppTray) -> Vec<String> {
        items(tray).into_iter().map(|item| item.label).collect()
    }

    #[test]
    fn describes_each_state_of_the_timer() {
        let label = |language, commands: &[Command], now| {
            let timer =
                commands.iter().fold(timer(Settings::default()), |timer, command| apply_command(timer, *command, 0));
            View::new(&timer, now, language).label
        };
        assert_eq!(label(Language::En, &[], 0), "Pomodoro — 25:00");
        assert_eq!(label(Language::En, &[Command::Toggle], 90_000), "Focus — 24 min left");
        assert_eq!(label(Language::En, &[Command::Toggle, Command::Toggle], 0), "Focus paused — 25:00 left");
        assert_eq!(label(Language::Pt, &[], 0), "Pomodoro — 25:00");
        assert_eq!(label(Language::Pt, &[Command::Toggle], 90_000), "Foco — faltam 24 min");
        assert_eq!(label(Language::Pt, &[Command::Toggle, Command::Toggle], 0), "Foco pausado — faltam 25:00");
    }

    #[test]
    fn names_the_breaks_and_the_tray_item() {
        let settings = Settings { breaks_enabled: true, long_break_every: 2, ..Settings::default() };
        let mut timer = timer(settings);
        let mut labels = Vec::new();
        for _ in 0..3 {
            timer = apply_command(apply_command(timer, Command::Skip, 0), Command::Toggle, 0);
            labels.push(View::new(&timer, 0, Language::En).label);
        }
        assert_eq!(labels, ["Short break — 5 min left", "Focus — 25 min left", "Long break — 15 min left"]);
        let (tray, _requests) = tray(&[], 0);
        assert_eq!((tray.id().as_str(), tray.title().as_str()), ("life-board-app", "Life Board"));
    }

    #[test]
    fn shows_the_app_name_when_idle_and_the_time_otherwise_on_hover() {
        assert_eq!(tray(&[], 0).0.tool_tip().title, "Life Board");
        assert_eq!(tray(&[Command::Toggle], 0).0.tool_tip().title, "Focus — 25 min left");
        assert_eq!(tray_in(Language::Pt, &[Command::Toggle], 0).0.tool_tip().title, "Foco — faltam 25 min");
    }

    #[test]
    fn changes_the_view_only_when_the_tray_would_look_different() {
        let timer = apply_command(timer(Settings::default()), Command::Toggle, 0);
        assert_eq!(View::new(&timer, 1_000, Language::En), View::new(&timer, 2_000, Language::En));
        assert_ne!(View::new(&timer, 1_000, Language::En), View::new(&timer, 2 * MINUTE_MS, Language::En));
        assert_ne!(View::new(&timer, 1_000, Language::En), View::new(&timer, 1_000, Language::Pt));
    }

    #[test]
    fn menu_items_send_their_action() {
        let (mut tray, mut requests) = tray(&[Command::Toggle], 0);
        assert_eq!(
            labels(&tray),
            ["Focus — 25 min left", "Pause", "Skip to next", "Reset timer", "Open Pomodoro", "Open Life Board", "Quit"]
        );
        for item in items(&tray).into_iter().skip(1) {
            (item.activate)(&mut tray);
        }
        let mut sent = Vec::new();
        while let Ok(action) = requests.try_recv() {
            sent.push(action);
        }
        assert!(matches!(
            &sent[..],
            [
                Action::Timer(Command::Toggle),
                Action::Timer(Command::Skip),
                Action::Timer(Command::Reset),
                Action::Open { route: Some(pomodoro), .. },
                Action::Open { route: None, .. },
                Action::Quit
            ] if pomodoro == "/pomodoro"
        ));
    }

    #[test]
    fn the_menu_speaks_the_chosen_language() {
        let (tray, _requests) = tray_in(Language::Pt, &[], 0);
        assert_eq!(
            labels(&tray),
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
        let (paused, _requests) = tray_in(Language::Pt, &[Command::Toggle, Command::Toggle], 0);
        assert_eq!(labels(&paused)[1], "Retomar");
    }

    #[test]
    fn reset_needs_a_started_timer() {
        let reset = |commands: &[Command]| {
            items(&tray(commands, 0).0).into_iter().find(|item| item.label == "Reset timer").expect("reset").enabled
        };
        assert!(!reset(&[]) && reset(&[Command::Toggle]));
    }

    #[test]
    fn shows_the_app_icon_when_idle_and_a_ring_otherwise() {
        let idle = tray(&[], 0).0.icon_pixmap();
        let running = tray(&[Command::Toggle], 0).0.icon_pixmap();
        let paused = tray(&[Command::Toggle, Command::Toggle], 5 * MINUTE_MS).0.icon_pixmap();
        assert_eq!((idle.len(), running.len(), paused.len()), (1, 1, 1));
        assert_ne!(idle[0].data, running[0].data);
    }
}
