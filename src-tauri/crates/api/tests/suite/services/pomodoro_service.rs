//! The service: files of 1.5.1, the update snapshot, completion on the wall clock and day rollover.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use life_board_api::services::date;
use life_board_api::services::pomodoro::service::{STATE_FILE, UPDATE_FILE, load};
use life_board_api::services::pomodoro::timer::{Command, MINUTE_MS, Phase, Settings, State, Status, Today};
use life_board_api::services::pomodoro::{Completion, Event, PomodoroError, PomodoroService};
use serde_json::{Value, json};
use tokio::sync::broadcast::Receiver;

use crate::common::{TEST_DIR_PREFIX, temp_dir};

/// `pomodoro.json` as 1.5.1 writes it.
const SAVED_BY_1_5_1: &str = r#"{"settings":{"focusMinutes":50,"shortBreakMinutes":10,"longBreakMinutes":30,"longBreakEvery":3,"dailyGoal":6,"breaksEnabled":true,"autoStart":true,"sound":false},"today":{"day":"2026-10-21","sessions":3,"focusMinutes":150},"cycle":2}"#;

fn noon() -> i64 {
    date::from_day_key("2026-10-21").unwrap().timestamp_millis() + 12 * 60 * MINUTE_MS
}

/// A clock the test moves by hand.
#[derive(Clone)]
struct TestClock(Arc<AtomicI64>);

impl TestClock {
    fn at(time: i64) -> Self {
        Self(Arc::new(AtomicI64::new(time)))
    }
    fn set(&self, time: i64) {
        self.0.store(time, Ordering::SeqCst);
    }
    fn start(&self, dir: &Path) -> PomodoroService {
        let time = self.0.clone();
        PomodoroService::start_with_clock(dir, Arc::new(move || time.load(Ordering::SeqCst)))
    }
}

fn write(dir: &Path, file: &str, contents: &str) {
    std::fs::write(dir.join(file), contents).unwrap();
}

fn saved(dir: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(dir.join(STATE_FILE)).unwrap()).unwrap()
}

async fn next_state(events: &mut Receiver<Event>) -> State {
    loop {
        if let Event::State(state) = events.recv().await.unwrap() {
            return state;
        }
    }
}

#[test]
fn loads_the_file_written_by_1_5_1() {
    let dir = temp_dir(TEST_DIR_PREFIX);
    write(dir.path(), STATE_FILE, SAVED_BY_1_5_1);
    let state = load(dir.path(), noon());
    let settings = Settings {
        focus_minutes: 50,
        short_break_minutes: 10,
        long_break_minutes: 30,
        long_break_every: 3,
        daily_goal: 6,
        breaks_enabled: true,
        auto_start: true,
        sound: false,
    };
    assert_eq!(
        state,
        State {
            phase: Phase::Focus,
            status: Status::Idle,
            duration_ms: 50 * MINUTE_MS,
            remaining_ms: 50 * MINUTE_MS,
            ends_at: None,
            cycle: 2,
            settings,
            today: Today { day: "2026-10-21".into(), sessions: 3, focus_minutes: 150 },
        }
    );
}

#[test]
fn falls_back_to_defaults_for_a_missing_or_corrupt_file() {
    let dir = temp_dir(TEST_DIR_PREFIX);
    let defaults = load(dir.path(), noon());
    assert_eq!((defaults.settings, defaults.cycle, defaults.status), (Settings::default(), 0, Status::Idle));
    assert_eq!(defaults.today, Today { day: "2026-10-21".into(), sessions: 0, focus_minutes: 0 });
    for corrupt in ["{not json", "null", "[]", "42", ""] {
        write(dir.path(), STATE_FILE, corrupt);
        assert_eq!(load(dir.path(), noon()), defaults, "{corrupt:?}");
    }
}

#[test]
fn sanitizes_each_saved_field_on_its_own() {
    let dir = temp_dir(TEST_DIR_PREFIX);
    let cases = [
        (
            json!({ "settings": { "focusMinutes": 500 }, "today": { "day": "2026-10-21", "sessions": 2.0, "focusMinutes": 50 }, "cycle": 3 }),
            180,
            2,
            3,
        ),
        (json!({ "today": { "day": "2026-10-21", "sessions": 1.5, "focusMinutes": 50 }, "cycle": -1 }), 25, 0, 0),
        (json!({ "today": { "day": 21, "sessions": 1, "focusMinutes": 50 }, "cycle": 1.5 }), 25, 0, 0),
        (json!({ "today": "2026-10-21", "cycle": "2" }), 25, 0, 0),
    ];
    for (file, focus, sessions, cycle) in cases {
        write(dir.path(), STATE_FILE, &file.to_string());
        let state = load(dir.path(), noon());
        assert_eq!(
            (state.settings.focus_minutes, state.today.sessions, state.cycle),
            (focus, sessions, cycle),
            "{file}"
        );
    }
}

#[test]
fn today_survives_a_restart_and_resets_on_a_new_day() {
    let dir = temp_dir(TEST_DIR_PREFIX);
    write(dir.path(), STATE_FILE, SAVED_BY_1_5_1);
    assert_eq!(load(dir.path(), noon() + 11 * 60 * MINUTE_MS).today.sessions, 3);
    let tomorrow = load(dir.path(), noon() + 24 * 60 * MINUTE_MS);
    assert_eq!(tomorrow.today, Today { day: "2026-10-22".into(), sessions: 0, focus_minutes: 0 });
    assert_eq!((tomorrow.cycle, tomorrow.settings.focus_minutes), (2, 50));
}

#[tokio::test(start_paused = true)]
async fn saves_each_change_and_starts_idle_after_a_normal_restart() {
    let dir = temp_dir(TEST_DIR_PREFIX);
    let clock = TestClock::at(noon());
    let service = clock.start(dir.path());
    let started = service.dispatch(Command::Start).await.unwrap();
    assert_eq!((started.status, started.ends_at), (Status::Running, Some(noon() + 25 * MINUTE_MS)));
    assert_eq!(service.state(), started);
    let updated = service.update_settings(json!({ "dailyGoal": 3, "sound": false })).await.unwrap();
    assert_eq!((updated.settings.daily_goal, updated.status), (3, Status::Running));
    assert_eq!(
        saved(dir.path()),
        json!({ "settings": updated.settings, "today": updated.today, "cycle": 0 }),
        "only preferences, today and the cycle are saved"
    );
    let text = std::fs::read_to_string(dir.path().join(STATE_FILE)).unwrap();
    assert!(text.starts_with(r#"{"settings":{"focusMinutes":25,"shortBreakMinutes":5,"#), "{text}");
    service.stop();

    let restarted = clock.start(dir.path()).state();
    assert_eq!((restarted.status, restarted.settings.daily_goal, restarted.settings.sound), (Status::Idle, 3, false));
}

#[tokio::test(start_paused = true)]
async fn completes_on_the_wall_clock_and_broadcasts_the_completion() {
    let dir = temp_dir(TEST_DIR_PREFIX);
    let clock = TestClock::at(noon());
    let service = clock.start(dir.path());
    service.update_settings(json!({ "breaksEnabled": true, "autoStart": true })).await.unwrap();
    let mut events = service.subscribe();
    service.dispatch(Command::Start).await.unwrap();
    assert_eq!(next_state(&mut events).await.status, Status::Running);

    // The computer slept through the end of the phase: it completes on the first tick after waking.
    let woke = noon() + 300 * MINUTE_MS;
    clock.set(woke);
    let next = next_state(&mut events).await;
    assert_eq!(
        (next.phase, next.status, next.ends_at),
        (Phase::ShortBreak, Status::Running, Some(woke + 5 * MINUTE_MS))
    );
    assert_eq!((next.today.sessions, next.today.focus_minutes, next.cycle), (1, 25, 1));
    assert_eq!(
        events.recv().await.unwrap(),
        Event::Completed(Completion { phase: Phase::Focus, next: Phase::ShortBreak, sound: true })
    );
    assert_eq!(saved(dir.path())["today"]["sessions"], 1);
}

#[tokio::test(start_paused = true)]
async fn does_not_complete_early() {
    let dir = temp_dir(TEST_DIR_PREFIX);
    let clock = TestClock::at(noon());
    let service = clock.start(dir.path());
    let mut events = service.subscribe();
    service.dispatch(Command::Start).await.unwrap();
    next_state(&mut events).await;
    clock.set(noon() + 25 * MINUTE_MS - 1);
    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    assert!(events.try_recv().is_err());
    clock.set(noon() + 25 * MINUTE_MS);
    let next = next_state(&mut events).await;
    assert_eq!((next.status, next.today.sessions), (Status::Idle, 1));
}

#[tokio::test(start_paused = true)]
async fn starts_a_new_day_at_midnight_and_on_the_next_command() {
    let dir = temp_dir(TEST_DIR_PREFIX);
    write(dir.path(), STATE_FILE, SAVED_BY_1_5_1);
    let midnight = date::from_day_key("2026-10-22").unwrap().timestamp_millis();
    let clock = TestClock::at(midnight - 1_000);
    let service = clock.start(dir.path());
    let mut events = service.subscribe();
    clock.set(midnight + 1);
    let rolled = next_state(&mut events).await;
    assert_eq!(rolled.today, Today { day: "2026-10-22".into(), sessions: 0, focus_minutes: 0 });

    clock.set(midnight + 24 * 60 * MINUTE_MS);
    let started = service.dispatch(Command::Start).await.unwrap();
    assert_eq!((started.today.day.as_str(), started.status), ("2026-10-23", Status::Running));
}

#[tokio::test(start_paused = true)]
async fn restores_a_running_or_paused_timer_once_after_an_update() {
    for paused in [false, true] {
        let dir = temp_dir(TEST_DIR_PREFIX);
        let clock = TestClock::at(noon());
        let service = clock.start(dir.path());
        service.dispatch(Command::Start).await.unwrap();
        clock.set(noon() + MINUTE_MS);
        if paused {
            service.dispatch(Command::Pause).await.unwrap();
        }
        service.preserve_for_update().await.unwrap();
        service.stop();
        let snapshot: Value = serde_json::from_slice(&std::fs::read(dir.path().join(UPDATE_FILE)).unwrap()).unwrap();
        assert_eq!(snapshot["remainingMs"], 24 * MINUTE_MS);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join(UPDATE_FILE)).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        let restart = noon() + 2 * MINUTE_MS;
        let restored = load(dir.path(), restart);
        let status = if paused { Status::Paused } else { Status::Running };
        let ends_at = (!paused).then_some(restart + 24 * MINUTE_MS);
        assert_eq!(
            (restored.phase, restored.status, restored.remaining_ms, restored.ends_at),
            (Phase::Focus, status, 24 * MINUTE_MS, ends_at)
        );
        assert!(!dir.path().join(UPDATE_FILE).exists());
        assert_eq!(load(dir.path(), restart).status, Status::Idle);
    }
}

#[tokio::test(start_paused = true)]
async fn an_expired_snapshot_completes_right_away() {
    let dir = temp_dir(TEST_DIR_PREFIX);
    let snapshot = json!({ "phase": "focus", "status": "running", "durationMs": 25 * MINUTE_MS, "remainingMs": 0 });
    write(dir.path(), UPDATE_FILE, &snapshot.to_string());
    let service = TestClock::at(noon()).start(dir.path());
    let mut events = service.subscribe();
    assert_eq!(service.state().ends_at, Some(noon()));
    let next = next_state(&mut events).await;
    assert_eq!((next.status, next.today.sessions), (Status::Idle, 1));
}

#[test]
fn ignores_and_removes_an_invalid_snapshot() {
    let valid =
        json!({ "phase": "longBreak", "status": "paused", "durationMs": 15 * MINUTE_MS, "remainingMs": 60_000 });
    let with = |key: &str, value: Value| {
        let mut snapshot = valid.clone();
        snapshot[key] = value;
        snapshot.to_string()
    };
    let invalid = [
        "{corrupt".to_owned(),
        with("status", json!("idle")),
        with("status", json!("stopped")),
        with("phase", json!("nap")),
        with("remainingMs", json!(-1)),
        with("remainingMs", json!(180 * MINUTE_MS + 1)),
        with("remainingMs", json!("60000")),
        with("durationMs", json!(0)),
        with("durationMs", json!(180 * MINUTE_MS + 1)),
    ];
    let dir = temp_dir(TEST_DIR_PREFIX);
    for snapshot in invalid {
        write(dir.path(), UPDATE_FILE, &snapshot);
        assert_eq!(load(dir.path(), noon()).status, Status::Idle, "{snapshot}");
        assert!(!dir.path().join(UPDATE_FILE).exists(), "{snapshot}");
    }
    write(dir.path(), UPDATE_FILE, &valid.to_string());
    let restored = load(dir.path(), noon());
    assert_eq!((restored.phase, restored.status, restored.remaining_ms), (Phase::LongBreak, Status::Paused, 60_000));
}

#[tokio::test(start_paused = true)]
async fn cancelling_an_update_removes_the_snapshot() {
    let dir = temp_dir(TEST_DIR_PREFIX);
    let service = TestClock::at(noon()).start(dir.path());
    service.dispatch(Command::Start).await.unwrap();
    service.preserve_for_update().await.unwrap();
    assert!(dir.path().join(UPDATE_FILE).exists());
    assert_eq!(service.cancel_update().await.unwrap().status, Status::Running);
    assert!(!dir.path().join(UPDATE_FILE).exists());
    service.cancel_update().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn reports_a_snapshot_that_cannot_be_written_or_removed() {
    let root = temp_dir(TEST_DIR_PREFIX);
    let service = TestClock::at(noon()).start(&root.path().join("missing"));
    assert!(matches!(service.preserve_for_update().await, Err(PomodoroError::Storage(_))));
    // The state still changes when it cannot be saved.
    assert_eq!(service.dispatch(Command::Start).await.unwrap().status, Status::Running);

    let dir = temp_dir(TEST_DIR_PREFIX);
    std::fs::create_dir(dir.path().join(UPDATE_FILE)).unwrap();
    let service = TestClock::at(noon()).start(dir.path());
    assert!(matches!(service.cancel_update().await, Err(PomodoroError::Storage(_))));
}

#[tokio::test(start_paused = true)]
async fn a_stopped_service_refuses_requests() {
    let dir = temp_dir(TEST_DIR_PREFIX);
    let service = TestClock::at(noon()).start(dir.path());
    service.stop();
    assert_eq!(service.dispatch(Command::Start).await, Err(PomodoroError::Stopped));
    assert_eq!(PomodoroError::Stopped.to_string(), "the pomodoro service stopped");
    assert_eq!(PomodoroError::Storage("denied".into()).to_string(), "storage: denied");
}

#[tokio::test]
async fn follows_the_api_clock_by_default() {
    let dir = temp_dir(TEST_DIR_PREFIX);
    let service = PomodoroService::start(dir.path());
    let started = service.dispatch(Command::Start).await.unwrap();
    let now = life_board_api::clock::now().timestamp_millis();
    assert!(started.ends_at.unwrap().abs_diff(now + 25 * MINUTE_MS) < 60_000);
    service.stop();
}
