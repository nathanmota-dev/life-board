//! The pomodoro state machine, ported from `desktop/src/pomodoro-timer.ts`.
//! MVP: settings are read from `pomodoro.json`, and nothing is written back.

use std::path::Path;

use serde::Deserialize;

const MINUTE_MS: i64 = 60_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Focus,
    ShortBreak,
    LongBreak,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Idle,
    Running,
    Paused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub focus_minutes: i64,
    pub short_break_minutes: i64,
    pub long_break_minutes: i64,
    pub long_break_every: i64,
    pub breaks_enabled: bool,
    pub auto_start: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            focus_minutes: 25,
            short_break_minutes: 5,
            long_break_minutes: 15,
            long_break_every: 4,
            breaks_enabled: false,
            auto_start: false,
        }
    }
}

impl Settings {
    fn clamped(self) -> Self {
        Self {
            focus_minutes: self.focus_minutes.clamp(1, 180),
            short_break_minutes: self.short_break_minutes.clamp(1, 60),
            long_break_minutes: self.long_break_minutes.clamp(1, 90),
            long_break_every: self.long_break_every.clamp(2, 8),
            ..self
        }
    }

    fn duration_ms(&self, phase: Phase) -> i64 {
        MINUTE_MS
            * match phase {
                Phase::Focus => self.focus_minutes,
                Phase::ShortBreak => self.short_break_minutes,
                Phase::LongBreak => self.long_break_minutes,
            }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timer {
    pub phase: Phase,
    pub status: Status,
    pub duration_ms: i64,
    remaining_ms: i64,
    /// Wall clock, so time spent suspended counts.
    ends_at: i64,
    cycle: i64,
    pub settings: Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Toggle,
    Skip,
    Reset,
}

impl Timer {
    pub fn new(settings: Settings, cycle: i64) -> Self {
        let duration_ms = settings.duration_ms(Phase::Focus);
        Self {
            phase: Phase::Focus,
            status: Status::Idle,
            duration_ms,
            remaining_ms: duration_ms,
            ends_at: 0,
            cycle: cycle.max(0),
            settings,
        }
    }

    /// Defaults when the file is missing or invalid.
    pub fn load(profile: &Path) -> Self {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Saved {
            settings: Settings,
            cycle: i64,
        }
        let saved: Saved = std::fs::read(profile.join("pomodoro.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self::new(saved.settings.clamped(), saved.cycle)
    }

    pub fn remaining(&self, now: i64) -> i64 {
        if self.status == Status::Running { (self.ends_at - now).max(0) } else { self.remaining_ms }
    }

    fn start(&mut self, now: i64) {
        self.status = Status::Running;
        self.ends_at = now + self.remaining_ms;
    }

    fn idle_at(&mut self, phase: Phase) {
        self.phase = phase;
        self.status = Status::Idle;
        self.duration_ms = self.settings.duration_ms(phase);
        self.remaining_ms = self.duration_ms;
    }

    pub fn apply(&mut self, command: Command, now: i64) {
        match command {
            Command::Toggle if self.status == Status::Running => {
                self.remaining_ms = self.remaining(now);
                self.status = Status::Paused;
            }
            Command::Toggle => self.start(now),
            Command::Skip => self.advance(),
            Command::Reset => self.idle_at(self.phase),
        }
    }

    fn advance(&mut self) {
        let next = match self.phase {
            Phase::Focus => {
                self.cycle += 1;
                match self.settings.breaks_enabled {
                    true if self.cycle % self.settings.long_break_every == 0 => Phase::LongBreak,
                    true => Phase::ShortBreak,
                    false => Phase::Focus,
                }
            }
            Phase::ShortBreak => Phase::Focus,
            Phase::LongBreak => {
                self.cycle = 0;
                Phase::Focus
            }
        };
        self.idle_at(next);
    }

    /// Ends the phase if its time is up and returns the one that finished.
    pub fn complete(&mut self, now: i64) -> Option<Phase> {
        if self.status != Status::Running || self.ends_at > now {
            return None;
        }
        let finished = self.phase;
        self.advance();
        if self.settings.auto_start {
            self.start(now);
        }
        Some(finished)
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    fn timer(breaks_enabled: bool, auto_start: bool) -> Timer {
        Timer::new(Settings { breaks_enabled, auto_start, ..Settings::default() }, 0)
    }

    #[test]
    fn pausing_keeps_the_time_left() {
        let mut timer = timer(false, false);
        timer.apply(Command::Toggle, 1_000);
        timer.apply(Command::Toggle, 61_000);
        assert_eq!((timer.status, timer.remaining(999_999)), (Status::Paused, 24 * MINUTE_MS));
        timer.apply(Command::Toggle, 100_000);
        assert_eq!(timer.remaining(160_000), 23 * MINUTE_MS);
        timer.apply(Command::Reset, 160_000);
        assert_eq!((timer.status, timer.remaining(0)), (Status::Idle, 25 * MINUTE_MS));
    }

    #[test]
    fn every_fourth_break_is_long() {
        let mut timer = timer(true, false);
        let mut phases = Vec::new();
        for _ in 0..9 {
            timer.apply(Command::Skip, 0);
            phases.push(timer.phase);
        }
        use Phase::{Focus, LongBreak, ShortBreak};
        assert_eq!(phases, [ShortBreak, Focus, ShortBreak, Focus, ShortBreak, Focus, LongBreak, Focus, ShortBreak]);
    }

    #[test]
    fn completes_after_a_suspend_and_auto_starts_from_now() {
        let mut timer = timer(false, true);
        timer.apply(Command::Toggle, 0);
        assert_eq!(timer.complete(25 * MINUTE_MS - 1), None);
        let woke = 300 * MINUTE_MS;
        assert_eq!(timer.complete(woke), Some(Phase::Focus));
        assert_eq!((timer.status, timer.remaining(woke)), (Status::Running, 25 * MINUTE_MS));
    }

    #[test]
    fn reads_and_clamps_the_saved_settings() {
        let dir = tempfile::tempdir().expect("temp dir");
        assert_eq!(Timer::load(dir.path()).duration_ms, 25 * MINUTE_MS);
        std::fs::write(dir.path().join("pomodoro.json"), r#"{"settings":{"focusMinutes":999,"sound":true},"cycle":2}"#)
            .expect("settings file");
        assert_eq!(Timer::load(dir.path()).duration_ms, 180 * MINUTE_MS);
    }
}
