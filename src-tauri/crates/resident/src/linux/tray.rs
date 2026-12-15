//! The tray icon and the menu of `desktop/src/tray.ts`.

use ksni::menu::StandardItem;
use ksni::{Icon, MenuItem, ToolTip, Tray};
use tokio::sync::mpsc::UnboundedSender;

use life_board_api::services::pomodoro::timer::{Command, Phase, State, Status, remaining_at};

use super::icon;

const FOCUS_COLOR: [u8; 3] = [0xFF, 0x89, 0x2B];
const BREAK_COLOR: [u8; 3] = [0x34, 0xC7, 0x59];
const RING_STEPS: i64 = 60;

pub enum Action {
    Open { activation_token: Option<String> },
    Timer(Command),
    Quit,
}

/// What the tray shows of the shared timer. It is republished over D-Bus only when this changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    label: String,
    status: Status,
    phase: Phase,
    step: i64,
}

impl View {
    pub fn new(timer: &State, now: i64) -> Self {
        let remaining = remaining_at(timer, now);
        let seconds = (remaining + 999) / 1000;
        let clock = format!("{:02}:{:02}", seconds / 60, seconds % 60);
        let phase = match timer.phase {
            Phase::Focus => "Focus",
            Phase::ShortBreak => "Short break",
            Phase::LongBreak => "Long break",
        };
        let label = match timer.status {
            Status::Idle => format!("Pomodoro — {clock}"),
            Status::Paused => format!("{phase} paused — {clock} left"),
            Status::Running => format!("{phase} — {} min left", (seconds + 59) / 60),
        };
        let step = (timer.duration_ms - remaining) * RING_STEPS / timer.duration_ms.max(1);
        Self { label, status: timer.status, phase: timer.phase, step }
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

    fn open(&mut self) {
        let activation_token = ksni::current_xdg_activation_token();
        let _ = self.actions.send(Action::Open { activation_token });
    }
}

impl Tray for AppTray {
    const MENU_ON_ACTIVATE: bool = true;

    fn id(&self) -> String {
        "life-board-mvp".into()
    }

    fn title(&self) -> String {
        "Life Board (MVP)".into()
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
        ToolTip { title: self.view.label.clone(), ..Default::default() }
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let toggle = match self.view.status {
            Status::Idle => "Start",
            Status::Running => "Pause",
            Status::Paused => "Resume",
        };
        let timer = |label: &str, enabled: bool, command: Command| -> MenuItem<Self> {
            let activate = move |tray: &mut Self| drop(tray.actions.send(Action::Timer(command)));
            StandardItem { label: label.into(), enabled, activate: Box::new(activate), ..Default::default() }.into()
        };
        vec![
            StandardItem { label: self.view.label.clone(), enabled: false, ..Default::default() }.into(),
            MenuItem::Separator,
            timer(toggle, true, Command::Toggle),
            timer("Skip to next", true, Command::Skip),
            timer("Reset timer", self.view.status != Status::Idle, Command::Reset),
            MenuItem::Separator,
            StandardItem { label: "Open Life Board".into(), activate: Box::new(Self::open), ..Default::default() }
                .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Quit".into(),
                activate: Box::new(|tray: &mut Self| drop(tray.actions.send(Action::Quit))),
                ..Default::default()
            }
            .into(),
        ]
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

    fn tray(commands: &[Command], now: i64) -> (AppTray, UnboundedReceiver<Action>) {
        let timer =
            commands.iter().fold(timer(Settings::default()), |timer, command| apply_command(timer, *command, 0));
        let (actions, requests) = unbounded_channel();
        (AppTray::new(View::new(&timer, now), actions), requests)
    }

    fn items(tray: &AppTray) -> Vec<StandardItem<AppTray>> {
        let standard = |item| if let MenuItem::Standard(item) = item { Some(item) } else { None };
        tray.menu().into_iter().filter_map(standard).collect()
    }

    #[test]
    fn describes_each_state_of_the_timer() {
        let label = |commands: &[Command], now| tray(commands, now).0.tool_tip().title;
        assert_eq!(label(&[], 0), "Pomodoro — 25:00");
        assert_eq!(label(&[Command::Toggle], 90_000), "Focus — 24 min left");
        assert_eq!(label(&[Command::Toggle, Command::Toggle], 0), "Focus paused — 25:00 left");
    }

    #[test]
    fn names_the_breaks_and_the_tray_item() {
        let settings = Settings { breaks_enabled: true, long_break_every: 2, ..Settings::default() };
        let mut timer = timer(settings);
        let mut labels = Vec::new();
        for _ in 0..3 {
            timer = apply_command(apply_command(timer, Command::Skip, 0), Command::Toggle, 0);
            labels.push(View::new(&timer, 0).label);
        }
        assert_eq!(labels, ["Short break — 5 min left", "Focus — 25 min left", "Long break — 15 min left"]);
        let (tray, _requests) = tray(&[], 0);
        assert_eq!((tray.id().as_str(), tray.title().as_str()), ("life-board-mvp", "Life Board (MVP)"));
    }

    #[test]
    fn changes_the_view_only_when_the_tray_would_look_different() {
        let timer = apply_command(timer(Settings::default()), Command::Toggle, 0);
        assert_eq!(View::new(&timer, 1_000), View::new(&timer, 2_000));
        assert_ne!(View::new(&timer, 1_000), View::new(&timer, 2 * MINUTE_MS));
    }

    #[test]
    fn menu_items_send_their_action() {
        let (mut tray, mut requests) = tray(&[Command::Toggle], 0);
        let labels: Vec<_> = items(&tray).into_iter().map(|item| item.label).collect();
        assert_eq!(labels, ["Focus — 25 min left", "Pause", "Skip to next", "Reset timer", "Open Life Board", "Quit"]);
        for item in items(&tray).into_iter().skip(1) {
            (item.activate)(&mut tray);
        }
        let mut sent = Vec::new();
        while let Ok(action) = requests.try_recv() {
            sent.push(action);
        }
        assert!(matches!(
            sent[..],
            [
                Action::Timer(Command::Toggle),
                Action::Timer(Command::Skip),
                Action::Timer(Command::Reset),
                Action::Open { .. },
                Action::Quit
            ]
        ));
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
