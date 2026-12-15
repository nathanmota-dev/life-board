//! The pomodoro state machine, formerly `desktop/src/pomodoro-timer.ts`. Pure functions over
//! plain data that take `now` in epoch milliseconds; [`super::service`] owns time and files.
//! The JSON keeps the camelCase shape of `web/src/types/pomodoro.ts`.

use chrono::DateTime;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::services::date;

pub const MINUTE_MS: i64 = 60_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    Focus,
    ShortBreak,
    LongBreak,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Idle,
    Running,
    Paused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub focus_minutes: i64,
    pub short_break_minutes: i64,
    pub long_break_minutes: i64,
    /// A long break replaces the short one after this many focus sessions.
    pub long_break_every: i64,
    pub daily_goal: i64,
    pub breaks_enabled: bool,
    pub auto_start: bool,
    pub sound: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            focus_minutes: 25,
            short_break_minutes: 5,
            long_break_minutes: 15,
            long_break_every: 4,
            daily_goal: 8,
            breaks_enabled: false,
            auto_start: false,
            sound: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Today {
    pub day: String,
    pub sessions: i64,
    pub focus_minutes: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub phase: Phase,
    pub status: Status,
    pub duration_ms: i64,
    /// Time left while idle or paused; while running it is derived from `ends_at`.
    pub remaining_ms: i64,
    pub ends_at: Option<i64>,
    /// Focus sessions finished in the current set (resets after a long break).
    pub cycle: i64,
    pub settings: Settings,
    pub today: Today,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Command {
    Start,
    Pause,
    Toggle,
    Reset,
    Skip,
    SelectPhase { phase: Phase },
}

/// The numeric settings and their inclusive limits.
const LIMITS: [(&str, i64, i64); 5] = [
    ("focusMinutes", 1, 180),
    ("shortBreakMinutes", 1, 60),
    ("longBreakMinutes", 1, 90),
    ("longBreakEvery", 2, 8),
    ("dailyGoal", 1, 24),
];

/// `Math.round`: halves round up.
pub fn js_round(value: f64) -> f64 {
    (value + 0.5).floor()
}

/// Merges untrusted input (IPC, the saved file) over `base`, clamping numbers to sane ranges.
pub fn sanitize_settings(input: &Value, base: Settings) -> Settings {
    let Some(source) = input.as_object() else { return base };
    let mut next = base;
    let numbers = [
        &mut next.focus_minutes,
        &mut next.short_break_minutes,
        &mut next.long_break_minutes,
        &mut next.long_break_every,
        &mut next.daily_goal,
    ];
    for ((key, min, max), field) in LIMITS.into_iter().zip(numbers) {
        if let Some(value) = source.get(key).and_then(Value::as_f64).filter(|value| value.is_finite()) {
            *field = js_round(value).clamp(min as f64, max as f64) as i64;
        }
    }
    let flags =
        [("breaksEnabled", &mut next.breaks_enabled), ("autoStart", &mut next.auto_start), ("sound", &mut next.sound)];
    for (key, field) in flags {
        if let Some(value) = source.get(key).and_then(Value::as_bool) {
            *field = value;
        }
    }
    next
}

/// A valid command, or `None` for anything else (`isPomodoroCommand`).
pub fn parse_command(value: &Value) -> Option<Command> {
    Command::deserialize(value).ok()
}

/// Local calendar day as `YYYY-MM-DD`.
pub fn day_key(now: i64) -> String {
    DateTime::from_timestamp_millis(now).map(date::to_day_key).unwrap_or_default()
}

pub fn empty_day(now: i64) -> Today {
    Today { day: day_key(now), sessions: 0, focus_minutes: 0 }
}

pub fn phase_minutes(phase: Phase, settings: &Settings) -> i64 {
    match phase {
        Phase::Focus => settings.focus_minutes,
        Phase::ShortBreak => settings.short_break_minutes,
        Phase::LongBreak => settings.long_break_minutes,
    }
}

fn idle_at(state: State, phase: Phase) -> State {
    let duration_ms = phase_minutes(phase, &state.settings) * MINUTE_MS;
    State { phase, status: Status::Idle, duration_ms, remaining_ms: duration_ms, ends_at: None, ..state }
}

pub fn create_state(settings: Settings, today: Today, cycle: i64) -> State {
    let base = State {
        phase: Phase::Focus,
        status: Status::Idle,
        duration_ms: 0,
        remaining_ms: 0,
        ends_at: None,
        cycle,
        settings,
        today,
    };
    idle_at(base, Phase::Focus)
}

pub fn remaining_at(state: &State, now: i64) -> i64 {
    match (state.status, state.ends_at) {
        (Status::Running, Some(ends_at)) => (ends_at - now).max(0),
        _ => state.remaining_ms,
    }
}

/// Starts a fresh day's stats once the date changes.
pub fn roll_day(state: State, now: i64) -> State {
    let day = day_key(now);
    if state.today.day == day { state } else { State { today: Today { day, sessions: 0, focus_minutes: 0 }, ..state } }
}

/// Ends the current phase and moves to the next one. `counted` is true when the
/// timer ran out (credits today's stats and honours auto-start), false on a skip.
pub fn advance(state: State, now: i64, counted: bool) -> State {
    let mut state = roll_day(state, now);
    let mut phase = Phase::Focus;
    match state.phase {
        Phase::Focus => {
            state.cycle += 1;
            if counted {
                state.today.sessions += 1;
                state.today.focus_minutes += js_round(state.duration_ms as f64 / MINUTE_MS as f64) as i64;
            }
            if state.settings.breaks_enabled {
                let long = state.cycle % state.settings.long_break_every == 0;
                phase = if long { Phase::LongBreak } else { Phase::ShortBreak };
            }
        }
        Phase::LongBreak => state.cycle = 0,
        Phase::ShortBreak => {}
    }
    let next = idle_at(state, phase);
    if counted && next.settings.auto_start { apply_command(next, Command::Start, now) } else { next }
}

pub fn apply_command(state: State, command: Command, now: i64) -> State {
    match command {
        Command::Start if state.status == Status::Running => state,
        Command::Start => State { status: Status::Running, ends_at: Some(now + state.remaining_ms), ..state },
        Command::Pause if state.status == Status::Running => {
            State { status: Status::Paused, remaining_ms: remaining_at(&state, now), ends_at: None, ..state }
        }
        Command::Pause => state,
        Command::Toggle => {
            let command = if state.status == Status::Running { Command::Pause } else { Command::Start };
            apply_command(state, command, now)
        }
        Command::Reset => {
            let phase = state.phase;
            idle_at(state, phase)
        }
        Command::Skip => advance(state, now, false),
        Command::SelectPhase { phase } => idle_at(state, phase),
    }
}

/// New durations apply right away to an idle timer, and from the next phase otherwise.
pub fn update_settings(state: State, patch: &Value) -> State {
    let settings = sanitize_settings(patch, state.settings);
    let next = State { settings, ..state };
    if next.status != Status::Idle {
        return next;
    }
    let phase = if settings.breaks_enabled { next.phase } else { Phase::Focus };
    idle_at(next, phase)
}
