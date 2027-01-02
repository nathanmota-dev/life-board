import { addDays, formatDate, fromDayKey, lastDays, startOfWeek, toDayKey } from "@/lib/dates"
import { habitUnit } from "@/lib/habits"
import { getLocale } from "@/lib/i18n"
import type {
  AmountRow, HabitStreaks, HabitSummary, HeatmapCell, HeatmapWeek, InsightCompletion, InsightDay, InsightHabit, InsightHighlight,
  InsightLog, InsightLogIndex, InsightOverviewKpis, InsightRange, InsightStripStatus, StreakRun, TrendRow, WeekdayRate,
} from "@/types/habit-insights"

export const INSIGHT_RANGE_DAYS: Record<InsightRange, number> = { "30d": 30, "90d": 90, year: 365 }

/** Streaks look back this far, whatever the selected range. */
export const STREAK_HISTORY_DAYS = 365

/** The accent tokens, so the Settings accent color reaches every habit series. */
export const HABIT_COLORS = ["var(--chart-1)", "var(--chart-2)", "var(--chart-3)", "var(--chart-4)", "var(--chart-5)"]

export function habitColor(index: number) {
  return HABIT_COLORS[index % HABIT_COLORS.length]
}

export function indexLogs(logs: InsightLog[]): InsightLogIndex {
  return new Map(logs.map((log) => [`${log.habitId}:${log.day}`, log]))
}

export function shiftDays(days: string[], offset: number) {
  return days.map((day) => toDayKey(addDays(fromDayKey(day), offset)))
}

export function insightDay(habit: InsightHabit, logs: InsightLogIndex, day: string): InsightDay {
  const log = logs.get(`${habit.id}:${day}`)
  const count = log?.count ?? 0
  const target = log?.target ?? habit.target
  const today = toDayKey()
  const tracked = day >= habit.startDay && day <= today
  const done = tracked && count >= target
  return { day, count, target, ratio: tracked ? Math.min(1, count / target) : 0, tracked, counted: tracked && (day < today || done), done }
}

export function percent(part: number, total: number) {
  return total ? Math.round((part / total) * 100) : null
}

export function completion(habits: InsightHabit[], logs: InsightLogIndex, days: string[]): InsightCompletion {
  const entries = habits.flatMap((habit) => days.map((day) => insightDay(habit, logs, day))).filter((entry) => entry.counted)
  const met = entries.filter((entry) => entry.done).length
  const partial = entries.filter((entry) => !entry.done && entry.count > 0).length
  return { rate: percent(met, entries.length), met, partial, missed: entries.length - met - partial, counted: entries.length }
}

export function streaks(habit: InsightHabit, logs: InsightLogIndex): HabitStreaks {
  const days = lastDays(STREAK_HISTORY_DAYS)
  const runs: StreakRun[] = []
  let run: StreakRun | null = null
  for (const day of days) {
    if (insightDay(habit, logs, day).done) {
      if (run) Object.assign(run, { end: day, length: run.length + 1 })
      else run = { start: day, end: day, length: 1 }
      continue
    }
    if (run) runs.push(run)
    run = null
  }
  if (run) runs.push(run)
  const yesterday = toDayKey(addDays(new Date(), -1))
  const last = runs.at(-1)
  const current = last && (last.end === toDayKey() || last.end === yesterday) ? last.length : 0
  const sorted = [...runs].sort((a, b) => b.length - a.length || b.end.localeCompare(a.end))
  return { current, best: sorted[0]?.length ?? 0, runs: sorted }
}

function stripStatus(entry: InsightDay): InsightStripStatus {
  if (!entry.tracked) return "off"
  if (entry.done) return "done"
  return entry.count > 0 ? "partial" : "missed"
}

export function habitSummary(habit: InsightHabit, index: number, logs: InsightLogIndex, days: string[]): HabitSummary {
  const current = completion([habit], logs, days)
  const previous = completion([habit], logs, shiftDays(days, -days.length))
  const entries = days.map((day) => insightDay(habit, logs, day))
  const counted = entries.filter((entry) => entry.counted)
  const total = entries.reduce((sum, entry) => sum + entry.count, 0)
  return {
    ...current, habit, color: habitColor(index),
    previousRate: previous.rate,
    delta: current.rate !== null && previous.rate !== null ? current.rate - previous.rate : null,
    streaks: streaks(habit, logs),
    average: counted.length ? Math.round(counted.reduce((sum, entry) => sum + entry.count, 0) / counted.length) : 0,
    total,
    strip: entries.slice(-30).map((entry) => ({ day: entry.day, status: stripStatus(entry) })),
  }
}

function level(ratio: number) {
  if (ratio <= 0) return 0
  if (ratio < 0.34) return 1
  if (ratio < 0.67) return 2
  return ratio < 1 ? 3 : 4
}

/** GitHub-style grid: one column per week (Sunday first), padded to whole weeks. Level -1 marks days with nothing tracked. */
export function heatmap(habits: InsightHabit[], logs: InsightLogIndex, days: string[]): HeatmapWeek[] {
  if (!days.length) return []
  const inRange = new Set(days)
  const weeks: HeatmapWeek[] = []
  let cursor = startOfWeek(fromDayKey(days[0]))
  let lastMonth = -1
  while (toDayKey(cursor) <= days.at(-1)!) {
    const cells: HeatmapCell[] = Array.from({ length: 7 }, (_, offset) => {
      const day = toDayKey(addDays(cursor, offset))
      const entries = habits.map((habit) => insightDay(habit, logs, day)).filter((entry) => entry.tracked)
      const ratio = entries.length ? entries.reduce((sum, entry) => sum + entry.ratio, 0) / entries.length : 0
      return {
        day, inRange: inRange.has(day), tracked: entries.length,
        level: inRange.has(day) && entries.length ? level(ratio) : -1,
        met: entries.filter((entry) => entry.done).length,
        count: entries.reduce((sum, entry) => sum + entry.count, 0),
        target: entries.reduce((sum, entry) => sum + entry.target, 0),
      }
    })
    const firstInRange = cells.find((cell) => cell.inRange)
    const month = firstInRange ? fromDayKey(firstInRange.day).getMonth() : lastMonth
    weeks.push({ key: toDayKey(cursor), month: month !== lastMonth ? formatDate(fromDayKey(firstInRange!.day), { month: "short" }) : null, cells })
    lastMonth = month
    cursor = addDays(cursor, 7)
  }
  return weeks
}

/** Completion per weekday, Sunday first, to show which days slip. */
export function weekdayRates(habits: InsightHabit[], logs: InsightLogIndex, days: string[]): WeekdayRate[] {
  const sunday = startOfWeek()
  return Array.from({ length: 7 }, (_, weekday) => {
    const matching = days.filter((day) => fromDayKey(day).getDay() === weekday)
    return { weekday, label: formatDate(addDays(sunday, weekday), { weekday: "short" }), rate: completion(habits, logs, matching).rate }
  })
}

/** Rolling 7-day completion for each habit; long ranges keep one point a week so lines stay readable. */
export function trendRows(habits: InsightHabit[], logs: InsightLogIndex, days: string[]): TrendRow[] {
  const step = days.length > 120 ? 7 : 1
  const sampled = days.filter((_, index) => (days.length - 1 - index) % step === 0)
  return sampled.map((day) => {
    const window = lastDays(7, fromDayKey(day))
    const row: TrendRow = { day, label: formatDate(fromDayKey(day)) }
    for (const habit of habits) row[habit.id] = completion([habit], logs, window).rate
    return row
  })
}

/** Daily amounts, or the weekly daily average on long ranges, split into met and partial bars. */
export function amountRows(habit: InsightHabit, logs: InsightLogIndex, days: string[]): AmountRow[] {
  const size = days.length > 120 ? 7 : 1
  const buckets: string[][] = []
  for (let index = days.length; index > 0; index -= size) buckets.unshift(days.slice(Math.max(0, index - size), index))
  return buckets.map((bucket) => {
    const entries = bucket.map((day) => insightDay(habit, logs, day)).filter((entry) => entry.tracked)
    const count = entries.length ? Math.round(entries.reduce((sum, entry) => sum + entry.count, 0) / entries.length) : 0
    const target = entries.at(-1)?.target ?? habit.target
    const met = entries.length > 0 && count >= target
    return { day: bucket[0], label: formatDate(fromDayKey(bucket[0])), count, target, met: met ? count : null, partial: met ? null : count }
  })
}

export function overviewKpis(habits: InsightHabit[], logs: InsightLogIndex, days: string[], summaries: HabitSummary[]): InsightOverviewKpis {
  const current = completion(habits, logs, days)
  const previous = completion(habits, logs, shiftDays(days, -days.length))
  const perDay = days.map((day) => habits.map((habit) => insightDay(habit, logs, day)).filter((entry) => entry.counted))
  const ranked = summaries.filter((summary) => summary.rate !== null)
  return {
    rate: current.rate,
    delta: current.rate !== null && previous.rate !== null ? current.rate - previous.rate : null,
    perfectDays: perDay.filter((entries) => entries.length > 0 && entries.every((entry) => entry.done)).length,
    countedDays: perDay.filter((entries) => entries.length > 0).length,
    topStreak: [...summaries].sort((a, b) => b.streaks.current - a.streaks.current)[0] ?? null,
    topHabit: [...ranked].sort((a, b) => (b.rate ?? 0) - (a.rate ?? 0))[0] ?? null,
  }
}

function weekdayHighlights(rates: WeekdayRate[]): InsightHighlight[] {
  const ranked = rates.filter((rate) => rate.rate !== null).sort((a, b) => (b.rate ?? 0) - (a.rate ?? 0))
  const best = ranked[0]
  const worst = ranked.at(-1)
  if (!best || !worst || best === worst) return []
  return [
    { key: "bestWeekday", tone: "positive", values: { day: best.label, rate: best.rate ?? 0 } },
    { key: "worstWeekday", tone: "warning", values: { day: worst.label, rate: worst.rate ?? 0 } },
  ]
}

/** Short observations for the overview, worded by the i18n keys under habits.insights.highlights. */
export function overviewHighlights(summaries: HabitSummary[], rates: WeekdayRate[]): InsightHighlight[] {
  const ranked = summaries.filter((summary) => summary.rate !== null).sort((a, b) => (b.rate ?? 0) - (a.rate ?? 0))
  const byDelta = summaries.filter((summary) => summary.delta !== null).sort((a, b) => (b.delta ?? 0) - (a.delta ?? 0))
  const items: InsightHighlight[] = []
  if (ranked[0]) items.push({ key: "topHabit", tone: "positive", values: { habit: `${ranked[0].habit.emoji} ${ranked[0].habit.name}`, rate: ranked[0].rate ?? 0 } })
  const rising = byDelta[0]
  if (rising && (rising.delta ?? 0) >= 5) items.push({ key: "improving", tone: "positive", values: { habit: `${rising.habit.emoji} ${rising.habit.name}`, delta: rising.delta ?? 0 } })
  const falling = byDelta.at(-1)
  if (falling && (falling.delta ?? 0) <= -5) items.push({ key: "slipping", tone: "warning", values: { habit: `${falling.habit.emoji} ${falling.habit.name}`, delta: Math.abs(falling.delta ?? 0) } })
  return [...items, ...weekdayHighlights(rates)]
}

export function habitHighlights(summary: HabitSummary, rates: WeekdayRate[]): InsightHighlight[] {
  const number = new Intl.NumberFormat(getLocale())
  const items: InsightHighlight[] = []
  const best = summary.streaks.runs[0]
  if (best) items.push({ key: "bestStreak", tone: "neutral", values: { count: best.length, date: formatDate(fromDayKey(best.end), { day: "numeric", month: "short" }) } })
  if (summary.delta !== null && summary.delta >= 5) items.push({ key: "habitImproving", tone: "positive", values: { delta: summary.delta } })
  if (summary.delta !== null && summary.delta <= -5) items.push({ key: "habitSlipping", tone: "warning", values: { delta: Math.abs(summary.delta) } })
  if (summary.average && summary.average < summary.habit.target) items.push({ key: "belowGoal", tone: "neutral", values: { average: number.format(summary.average), target: number.format(summary.habit.target), unit: habitUnit(summary.habit.unit) } })
  return [...items, ...weekdayHighlights(rates)]
}
