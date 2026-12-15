//! The state machine, with the cases that pinned `desktop/src/pomodoro-timer.ts`. Day keys
//! use the local time zone, so the suite also runs with `TZ=America/Sao_Paulo`.

use life_board_api::services::date;
use life_board_api::services::pomodoro::timer::{
    Command, MINUTE_MS, Phase, Settings, State, Status, Today, advance, apply_command, create_state, day_key,
    empty_day, js_round, parse_command, phase_minutes, remaining_at, roll_day, sanitize_settings, update_settings,
};
use rstest::rstest;
use serde_json::{Value, json};

/// Local noon of 2026-10-21, so a few hours either way stay on the same day.
fn noon() -> i64 {
    date::from_day_key("2026-10-21").unwrap().timestamp_millis() + 12 * 60 * MINUTE_MS
}

fn next_day() -> i64 {
    noon() + 24 * 60 * MINUTE_MS
}

fn state_with(settings: Settings) -> State {
    create_state(settings, empty_day(noon()), 0)
}

fn fresh() -> State {
    state_with(Settings::default())
}

fn breaks(long_break_every: i64, auto_start: bool) -> State {
    state_with(Settings { breaks_enabled: true, long_break_every, auto_start, ..Settings::default() })
}

fn run(state: State, commands: &[Command]) -> State {
    commands.iter().fold(state, |state, command| apply_command(state, *command, noon()))
}

#[test]
fn starts_idle_on_focus_with_the_default_settings() {
    let state = fresh();
    assert_eq!((state.phase, state.status, state.ends_at, state.cycle), (Phase::Focus, Status::Idle, None, 0));
    assert_eq!((state.duration_ms, state.remaining_ms), (25 * MINUTE_MS, 25 * MINUTE_MS));
    assert_eq!(state.today, Today { day: "2026-10-21".into(), sessions: 0, focus_minutes: 0 });
    assert_eq!(
        Settings::default(),
        Settings {
            focus_minutes: 25,
            short_break_minutes: 5,
            long_break_minutes: 15,
            long_break_every: 4,
            daily_goal: 8,
            breaks_enabled: false,
            auto_start: false,
            sound: true,
        }
    );
}

#[test]
fn keeps_the_camel_case_json_of_the_web_types() {
    let state = apply_command(fresh(), Command::Start, 1_000);
    assert_eq!(
        serde_json::to_value(&state).unwrap(),
        json!({
            "phase": "focus", "status": "running", "durationMs": 1_500_000, "remainingMs": 1_500_000, "endsAt": 1_501_000,
            "cycle": 0,
            "settings": { "focusMinutes": 25, "shortBreakMinutes": 5, "longBreakMinutes": 15, "longBreakEvery": 4,
                "dailyGoal": 8, "breaksEnabled": false, "autoStart": false, "sound": true },
            "today": { "day": "2026-10-21", "sessions": 0, "focusMinutes": 0 },
        })
    );
    assert_eq!(serde_json::from_value::<State>(serde_json::to_value(&state).unwrap()).unwrap(), state);
    assert_eq!(serde_json::to_value(Phase::ShortBreak).unwrap(), "shortBreak");
    assert_eq!(serde_json::to_value(Phase::LongBreak).unwrap(), "longBreak");
    assert_eq!(serde_json::to_value(Status::Paused).unwrap(), "paused");
}

#[test]
fn start_counts_down_from_now_and_ignores_a_running_timer() {
    let started = apply_command(fresh(), Command::Start, 1_000);
    assert_eq!((started.status, started.ends_at), (Status::Running, Some(1_000 + 25 * MINUTE_MS)));
    assert_eq!(apply_command(started.clone(), Command::Start, 9_000), started);
    assert_eq!(remaining_at(&started, 1_000 + 10 * MINUTE_MS), 15 * MINUTE_MS);
    assert_eq!(remaining_at(&started, 1_000 + 99 * MINUTE_MS), 0);
}

#[test]
fn pause_keeps_the_time_left_and_only_applies_while_running() {
    let paused = apply_command(apply_command(fresh(), Command::Start, 0), Command::Pause, MINUTE_MS);
    assert_eq!((paused.status, paused.remaining_ms, paused.ends_at), (Status::Paused, 24 * MINUTE_MS, None));
    assert_eq!(remaining_at(&paused, 99 * MINUTE_MS), 24 * MINUTE_MS);
    assert_eq!(apply_command(paused.clone(), Command::Pause, 0), paused);
    assert_eq!(apply_command(fresh(), Command::Pause, 0), fresh());
    let resumed = apply_command(paused, Command::Start, 10 * MINUTE_MS);
    assert_eq!((resumed.status, resumed.ends_at), (Status::Running, Some(34 * MINUTE_MS)));
}

#[test]
fn toggle_starts_pauses_and_resumes() {
    let statuses: Vec<_> = (0..3)
        .scan(fresh(), |state, step| {
            *state = apply_command(state.clone(), Command::Toggle, step * MINUTE_MS);
            Some((state.status, state.remaining_ms))
        })
        .collect();
    assert_eq!(
        statuses,
        [(Status::Running, 25 * MINUTE_MS), (Status::Paused, 24 * MINUTE_MS), (Status::Running, 24 * MINUTE_MS)]
    );
}

#[rstest]
#[case::idle(&[])]
#[case::running(&[Command::Start])]
#[case::paused(&[Command::Start, Command::Pause])]
fn reset_returns_to_the_full_phase(#[case] commands: &[Command]) {
    let state = run(breaks(4, false), &[&[Command::SelectPhase { phase: Phase::ShortBreak }], commands].concat());
    let reset = apply_command(state, Command::Reset, noon() + MINUTE_MS);
    assert_eq!((reset.phase, reset.status, reset.ends_at), (Phase::ShortBreak, Status::Idle, None));
    assert_eq!(reset.remaining_ms, 5 * MINUTE_MS);
}

#[rstest]
#[case::idle(&[])]
#[case::running(&[Command::Start])]
#[case::paused(&[Command::Start, Command::Pause])]
fn select_phase_stops_the_timer_on_that_phase(#[case] commands: &[Command]) {
    let state = run(fresh(), commands);
    let selected = apply_command(state, Command::SelectPhase { phase: Phase::LongBreak }, noon());
    assert_eq!(
        (selected.phase, selected.status, selected.duration_ms),
        (Phase::LongBreak, Status::Idle, 15 * MINUTE_MS)
    );
    assert_eq!((selected.remaining_ms, selected.ends_at, selected.cycle), (15 * MINUTE_MS, None, 0));
}

#[rstest]
#[case::idle(&[])]
#[case::running(&[Command::Start])]
#[case::paused(&[Command::Start, Command::Pause])]
fn skip_moves_on_without_counting_or_auto_starting(#[case] commands: &[Command]) {
    let skipped = apply_command(run(breaks(4, true), commands), Command::Skip, noon());
    assert_eq!((skipped.phase, skipped.status, skipped.cycle), (Phase::ShortBreak, Status::Idle, 1));
    assert_eq!((skipped.today.sessions, skipped.today.focus_minutes), (0, 0));
}

#[test]
fn without_breaks_focus_follows_focus() {
    let skipped = apply_command(fresh(), Command::Skip, noon());
    assert_eq!((skipped.phase, skipped.cycle, skipped.duration_ms), (Phase::Focus, 1, 25 * MINUTE_MS));
}

#[rstest]
#[case(2, &[Phase::ShortBreak, Phase::Focus, Phase::LongBreak, Phase::Focus, Phase::ShortBreak])]
#[case(4, &[Phase::ShortBreak, Phase::Focus, Phase::ShortBreak, Phase::Focus, Phase::ShortBreak, Phase::Focus,
    Phase::LongBreak, Phase::Focus, Phase::ShortBreak])]
fn a_long_break_comes_every_n_sessions_and_restarts_the_cycle(#[case] every: i64, #[case] expected: &[Phase]) {
    let mut state = breaks(every, false);
    let mut phases = Vec::new();
    let mut cycles = Vec::new();
    for _ in expected {
        state = apply_command(state, Command::Skip, noon());
        phases.push(state.phase);
        cycles.push(state.cycle);
    }
    assert_eq!(phases, expected);
    let after_long = phases.iter().position(|phase| *phase == Phase::LongBreak).unwrap() + 1;
    assert_eq!(cycles[after_long], 0);
    assert_eq!(cycles[after_long - 1], every);
}

#[test]
fn a_finished_focus_counts_today_and_moves_to_a_break() {
    let state = apply_command(breaks(4, false), Command::Start, noon());
    let next = advance(state, noon() + 25 * MINUTE_MS, true);
    assert_eq!((next.phase, next.status, next.cycle), (Phase::ShortBreak, Status::Idle, 1));
    assert_eq!((next.today.sessions, next.today.focus_minutes), (1, 25));
    let after_break = advance(apply_command(next, Command::Start, noon()), noon() + 30 * MINUTE_MS, true);
    assert_eq!((after_break.phase, after_break.today.sessions, after_break.today.focus_minutes), (Phase::Focus, 1, 25));
}

#[test]
fn credits_the_rounded_minutes_of_the_phase() {
    let state = State { duration_ms: 90 * 1_000, ..apply_command(fresh(), Command::Start, noon()) };
    assert_eq!(advance(state, noon(), true).today.focus_minutes, 2);
}

#[test]
fn auto_start_runs_the_next_phase_from_now() {
    let state = apply_command(breaks(4, true), Command::Start, noon());
    let woke = noon() + 300 * MINUTE_MS;
    let next = advance(state, woke, true);
    assert_eq!(
        (next.phase, next.status, next.ends_at),
        (Phase::ShortBreak, Status::Running, Some(woke + 5 * MINUTE_MS))
    );
    let manual = advance(apply_command(breaks(4, false), Command::Start, noon()), woke, true);
    assert_eq!((manual.status, manual.ends_at), (Status::Idle, None));
}

#[test]
fn a_new_day_starts_fresh_statistics() {
    let finished = advance(apply_command(fresh(), Command::Start, noon()), noon() + 25 * MINUTE_MS, true);
    assert_eq!(finished.today.sessions, 1);
    let same = roll_day(finished.clone(), noon() + 60 * MINUTE_MS);
    assert_eq!(same, finished);
    let rolled = roll_day(finished.clone(), next_day());
    assert_eq!(rolled.today, Today { day: "2026-10-22".into(), sessions: 0, focus_minutes: 0 });
    assert_eq!((rolled.cycle, rolled.settings), (finished.cycle, finished.settings));
    // A session that ends after midnight counts on the new day.
    let late = advance(apply_command(finished, Command::Start, noon()), next_day(), true);
    assert_eq!((late.today.day.as_str(), late.today.sessions, late.today.focus_minutes), ("2026-10-22", 1, 25));
}

#[test]
fn day_keys_follow_the_local_midnight() {
    let midnight = date::from_day_key("2026-10-21").unwrap().timestamp_millis();
    assert_eq!((day_key(midnight - 1).as_str(), day_key(midnight).as_str()), ("2026-10-20", "2026-10-21"));
    assert_eq!(empty_day(midnight), Today { day: "2026-10-21".into(), sessions: 0, focus_minutes: 0 });
    assert_eq!(day_key(i64::MAX), "");
}

#[test]
fn phase_minutes_come_from_the_settings() {
    let settings =
        Settings { focus_minutes: 50, short_break_minutes: 10, long_break_minutes: 30, ..Settings::default() };
    let minutes: Vec<_> = [Phase::Focus, Phase::ShortBreak, Phase::LongBreak]
        .iter()
        .map(|phase| phase_minutes(*phase, &settings))
        .collect();
    assert_eq!(minutes, [50, 10, 30]);
}

#[rstest]
#[case::low(json!({ "focusMinutes": 0, "shortBreakMinutes": -5, "longBreakMinutes": 0, "longBreakEvery": 1, "dailyGoal": 0 }),
    [1, 1, 1, 2, 1])]
#[case::high(json!({ "focusMinutes": 999, "shortBreakMinutes": 61, "longBreakMinutes": 91, "longBreakEvery": 9, "dailyGoal": 25 }),
    [180, 60, 90, 8, 24])]
#[case::rounded(json!({ "focusMinutes": 24.5, "shortBreakMinutes": 5.4, "longBreakMinutes": 14.6, "longBreakEvery": 3.5, "dailyGoal": 7.49 }),
    [25, 5, 15, 4, 7])]
#[case::ignored(json!({ "focusMinutes": "50", "shortBreakMinutes": null, "longBreakMinutes": true, "longBreakEvery": [3], "dailyGoal": {} }),
    [25, 5, 15, 4, 8])]
fn clamps_and_rounds_numeric_settings(#[case] input: Value, #[case] expected: [i64; 5]) {
    let settings = sanitize_settings(&input, Settings::default());
    let numbers = [
        settings.focus_minutes,
        settings.short_break_minutes,
        settings.long_break_minutes,
        settings.long_break_every,
        settings.daily_goal,
    ];
    assert_eq!(numbers, expected);
}

#[test]
fn merges_flags_over_the_base_and_ignores_anything_else() {
    let base = Settings { focus_minutes: 40, sound: false, ..Settings::default() };
    let merged = sanitize_settings(&json!({ "breaksEnabled": true, "autoStart": "yes", "sound": 1, "extra": 3 }), base);
    assert_eq!(merged, Settings { breaks_enabled: true, ..base });
    for input in [Value::Null, json!(3), json!("settings"), json!([1, 2])] {
        assert_eq!(sanitize_settings(&input, base), base, "{input}");
    }
    assert_eq!((js_round(2.5), js_round(-2.5), js_round(2.4)), (3.0, -2.0, 2.0));
}

#[test]
fn accepts_only_valid_commands() {
    let valid = [
        (json!({ "type": "start" }), Command::Start),
        (json!({ "type": "pause" }), Command::Pause),
        (json!({ "type": "toggle" }), Command::Toggle),
        (json!({ "type": "reset" }), Command::Reset),
        (json!({ "type": "skip", "extra": true }), Command::Skip),
        (json!({ "type": "select-phase", "phase": "shortBreak" }), Command::SelectPhase { phase: Phase::ShortBreak }),
    ];
    for (input, command) in valid {
        assert_eq!(parse_command(&input), Some(command), "{input}");
    }
    let invalid = [
        Value::Null,
        json!("start"),
        json!({}),
        json!({ "type": "stop" }),
        json!({ "type": "select-phase" }),
        json!({ "type": "select-phase", "phase": "nap" }),
    ];
    for input in invalid {
        assert_eq!(parse_command(&input), None, "{input}");
    }
}

#[test]
fn new_settings_apply_at_once_to_an_idle_timer() {
    let selected = apply_command(breaks(4, false), Command::SelectPhase { phase: Phase::LongBreak }, noon());
    let updated = update_settings(selected.clone(), &json!({ "longBreakMinutes": 30, "dailyGoal": 4 }));
    assert_eq!(
        (updated.phase, updated.duration_ms, updated.remaining_ms),
        (Phase::LongBreak, 30 * MINUTE_MS, 30 * MINUTE_MS)
    );
    assert_eq!(updated.settings.daily_goal, 4);
    // Turning breaks off goes back to focus.
    let focus = update_settings(selected, &json!({ "breaksEnabled": false, "focusMinutes": 45 }));
    assert_eq!((focus.phase, focus.duration_ms, focus.status), (Phase::Focus, 45 * MINUTE_MS, Status::Idle));
}

#[rstest]
#[case::running(&[Command::Start])]
#[case::paused(&[Command::Start, Command::Pause])]
fn new_settings_wait_for_the_next_phase_of_a_started_timer(#[case] commands: &[Command]) {
    let started = run(fresh(), commands);
    let updated = update_settings(started.clone(), &json!({ "focusMinutes": 50, "breaksEnabled": true }));
    assert_eq!(
        updated,
        State { settings: Settings { focus_minutes: 50, breaks_enabled: true, ..started.settings }, ..started }
    );
    let next = advance(updated, noon() + 25 * MINUTE_MS, false);
    assert_eq!((next.phase, next.duration_ms), (Phase::ShortBreak, 5 * MINUTE_MS));
}
