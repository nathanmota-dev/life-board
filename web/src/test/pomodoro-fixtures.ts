import type { PomodoroSettings, PomodoroState } from "@/types/pomodoro"

/** The API's default settings (`services/pomodoro/timer.rs`). */
export const DEFAULT_POMODORO_SETTINGS: PomodoroSettings = {
  focusMinutes: 25,
  shortBreakMinutes: 5,
  longBreakMinutes: 15,
  longBreakEvery: 4,
  dailyGoal: 8,
  breaksEnabled: false,
  autoStart: false,
  sound: true,
}

/** An idle focus phase, as the API sends it on a fresh profile. */
export const pomodoroStateFixture = (extra: Partial<PomodoroState> = {}): PomodoroState => ({
  phase: "focus",
  status: "idle",
  durationMs: 25 * 60_000,
  remainingMs: 25 * 60_000,
  endsAt: null,
  cycle: 0,
  settings: DEFAULT_POMODORO_SETTINGS,
  today: { day: "2026-10-19", sessions: 0, focusMinutes: 0 },
  ...extra,
})
