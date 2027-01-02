import { addDays, lastDays, toDayKey } from "@/lib/dates"
import { indexLogs } from "@/lib/habit-insights"
import type { InsightData, InsightHabit, InsightLog } from "@/types/habit-insights"

// Preview only: sample habits and two years of check-ins until the API serves the insights queries.

type MockProfile = InsightHabit & { step: number; base: number; weekend: number; trend: number; seed: number; startedDaysAgo: number }

const PROFILES: Omit<MockProfile, "startDay">[] = [
  { id: "mock-water", name: "Drink water", emoji: "💧", unit: "ml", target: 3000, step: 500, base: 0.5, weekend: -0.2, trend: 0.3, seed: 11, startedDaysAgo: 700 },
  { id: "mock-english", name: "Study English", emoji: "📚", unit: "min", target: 30, step: 10, base: 0.62, weekend: -0.35, trend: 0.08, seed: 23, startedDaysAgo: 220 },
  { id: "mock-workout", name: "Workout", emoji: "🏋️", unit: "times", target: 1, step: 1, base: 0.42, weekend: 0.12, trend: 0.18, seed: 37, startedDaysAgo: 400 },
  { id: "mock-read", name: "Read", emoji: "📖", unit: "pages", target: 20, step: 5, base: 0.78, weekend: 0.1, trend: -0.3, seed: 41, startedDaysAgo: 700 },
  { id: "mock-meditate", name: "Meditate", emoji: "🧘", unit: "min", target: 10, step: 5, base: 0.3, weekend: 0, trend: 0.45, seed: 53, startedDaysAgo: 120 },
]

/** Small seeded generator so the preview looks the same on every render. */
function random(seed: number) {
  let state = seed
  return () => {
    state = (state + 0x6d2b79f5) | 0
    let value = Math.imul(state ^ (state >>> 15), 1 | state)
    value = (value + Math.imul(value ^ (value >>> 7), 61 | value)) ^ value
    return ((value ^ (value >>> 14)) >>> 0) / 4294967296
  }
}

function mockLogs(profile: MockProfile): InsightLog[] {
  const next = random(profile.seed)
  const days = lastDays(profile.startedDaysAgo)
  const logs: InsightLog[] = []
  let metYesterday = false
  days.forEach((day, index) => {
    const weekday = new Date(`${day}T12:00:00`).getDay()
    const weekend = weekday === 0 || weekday === 6 ? profile.weekend : 0
    const chance = profile.base + profile.trend * (index / days.length) + weekend + (metYesterday ? 0.12 : -0.05)
    const roll = next()
    const today = day === toDayKey()
    if (roll < chance && !(today && next() < 0.5)) {
      const extra = next() < 0.25 ? profile.step : 0
      logs.push({ habitId: profile.id, day, count: profile.target + extra, target: profile.target })
      metYesterday = true
      return
    }
    metYesterday = false
    if (roll < chance + 0.22 && profile.target > profile.step) {
      const steps = Math.max(1, Math.floor((profile.target / profile.step) * (0.2 + next() * 0.7)))
      logs.push({ habitId: profile.id, day, count: Math.min(profile.target - profile.step, steps * profile.step), target: profile.target })
    }
  })
  return logs
}

export function mockInsightData(): InsightData {
  const profiles = PROFILES.map((profile) => ({ ...profile, startDay: toDayKey(addDays(new Date(), 1 - profile.startedDaysAgo)) }))
  return {
    habits: profiles.map(({ id, name, emoji, unit, target, startDay }) => ({ id, name, emoji, unit, target, startDay })),
    logs: indexLogs(profiles.flatMap(mockLogs)),
  }
}
