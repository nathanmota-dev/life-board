import { describe, expect, it } from "vitest"
import { cyclePosition, formatCountdown, matchesPreset, phaseProgress, POMODORO_PRESETS, remainingMs, sessionsUntilLongBreak } from "@/lib/pomodoro"

import { DEFAULT_POMODORO_SETTINGS, pomodoroStateFixture } from "@/test/pomodoro-fixtures"

// The state machine itself lives in the API; its cases are in `services/pomodoro_timer.rs`.

const MINUTE = 60_000
const NOW = new Date(2026, 9, 19, 15, 0).getTime()

describe("pomodoro helpers", () => {
  it("formats the countdown, rounding up to the next second", () => {
    expect(formatCountdown(25 * MINUTE)).toBe("25:00")
    expect(formatCountdown(61_001)).toBe("01:02")
    expect(formatCountdown(90 * MINUTE)).toBe("1:30:00")
    expect(formatCountdown(-5)).toBe("00:00")
  })

  it("derives the time left and progress of a running timer", () => {
    const running = pomodoroStateFixture({ status: "running", endsAt: NOW + 25 * MINUTE })
    const remaining = remainingMs(running, NOW + 5 * MINUTE)
    expect(remaining).toBe(20 * MINUTE)
    expect(phaseProgress(running, remaining)).toBeCloseTo(0.2)
  })

  it("tracks the position within a set", () => {
    const state = pomodoroStateFixture()
    expect(cyclePosition({ ...state, cycle: 0 })).toEqual({ filled: 0, current: 1, total: 4 })
    expect(cyclePosition({ ...state, cycle: 2 })).toEqual({ filled: 2, current: 3, total: 4 })
    expect(cyclePosition({ ...state, phase: "longBreak", cycle: 4 })).toEqual({ filled: 4, current: 4, total: 4 })
    expect(sessionsUntilLongBreak(3, 4)).toBe(1)
    expect(sessionsUntilLongBreak(0, 4)).toBe(4)
  })

  it("recognises the active preset", () => {
    expect(POMODORO_PRESETS.filter((preset) => matchesPreset(DEFAULT_POMODORO_SETTINGS, preset)).map(({ id }) => id)).toEqual(["classic"])
  })
})
