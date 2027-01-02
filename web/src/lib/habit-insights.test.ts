import { expect, it } from "vitest"
import { lastDays } from "@/lib/dates"
import { amountRows, habitHighlights, habitSummary, heatmap, indexLogs, overviewHighlights, trendRows } from "@/lib/habit-insights"

const habit = { id: "read", name: "Read", emoji: "📖", unit: "pages", target: 10, startDay: "2020-01-01" }

it("uses historical targets and leaves an unfinished today out of the rate and streak", () => {
  const days = lastDays(5)
  const logs = indexLogs([0, 3, 5, 10, 2].map((count, index) => ({
    habitId: habit.id, day: days[index], count, target: index === 2 ? 5 : 10,
  })))
  const summary = habitSummary(habit, 0, logs, days)
  expect(summary).toMatchObject({
    rate: 50, met: 2, partial: 1, missed: 1, counted: 4, average: 5, total: 20,
    streaks: { current: 2, best: 2 },
  })
  expect(heatmap([habit], logs, days).flatMap((week) => week.cells).filter((cell) => cell.inRange)
    .map((cell) => cell.level)).toEqual([0, 1, 4, 4, 1])
  expect(heatmap([habit], logs, [])).toEqual([])
})

it("compares consecutive periods and distinguishes improvements from declines", () => {
  const days = lastDays(7)
  const summaries = [days, lastDays(14).slice(0, 7)].map((period) => {
    const logs = indexLogs(period.map((day) => ({ habitId: habit.id, day, count: 10, target: 10 })))
    return habitSummary(habit, 0, logs, days)
  })
  expect(summaries.map((summary) => summary.delta)).toEqual([100, -100])
  expect(habitHighlights(summaries[0], [])).toContainEqual(expect.objectContaining({ key: "habitImproving" }))
  expect(habitHighlights(summaries[1], [])).toContainEqual(expect.objectContaining({ key: "habitSlipping" }))
  expect(overviewHighlights(summaries, []).map((item) => item.key)).toEqual(["topHabit", "improving", "slipping"])
})

it("anchors weekly samples to today and averages only tracked days", () => {
  const days = lastDays(365)
  const recent = { ...habit, startDay: days[363] }
  const logs = indexLogs([{ habitId: habit.id, day: days[364], count: 12, target: 10 }])
  const amounts = amountRows(recent, logs, days)
  expect(amounts).toHaveLength(53)
  expect(amounts[0]).toMatchObject({ count: 0, met: null })
  expect(amounts.at(-1)).toMatchObject({ count: 6, partial: 6 })
  expect(trendRows([recent], logs, days).at(-1)).toMatchObject({ day: days[364], read: 50 })
})
