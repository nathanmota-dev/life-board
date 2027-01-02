import { BarChart3, CalendarDays, CalendarRange, Flame } from "lucide-react"
import { useTranslation } from "react-i18next"
import { HabitAmountChart } from "@/components/habits/insights/habit-amount-chart"
import { HabitHeatmap } from "@/components/habits/insights/habit-heatmap"
import { HabitHighlights } from "@/components/habits/insights/habit-highlights"
import { HabitStreakList } from "@/components/habits/insights/habit-streak-list"
import { HabitWeekdayChart } from "@/components/habits/insights/habit-weekday-chart"
import { InsightKpi } from "@/components/habits/insights/insight-kpi"
import { BackButton } from "@/components/shared/back-button"
import { Panel } from "@/components/workspace-ui"
import { formatDate, fromDayKey } from "@/lib/dates"
import { habitHighlights, weekdayRates } from "@/lib/habit-insights"
import { habitUnit } from "@/lib/habits"
import { getLocale } from "@/lib/i18n"
import type { HabitInsightDetailProps } from "@/types/habit-insights"

/** One habit in depth: its calendar, amounts against the goal, weekday pattern and streak history. */
export function HabitInsightDetail({ data, days, summary, onBack, onSelect }: HabitInsightDetailProps) {
  const { t } = useTranslation()
  const { habit } = summary
  const unit = habitUnit(habit.unit)
  const number = new Intl.NumberFormat(getLocale())
  const highlights = habitHighlights(summary, weekdayRates([habit], data.logs, days))

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex min-w-0 items-center gap-3">
          <BackButton onClick={onBack} />
          <span className="flex size-10 shrink-0 items-center justify-center rounded-xl bg-muted text-xl">{habit.emoji}</span>
          <div className="min-w-0">
            <h3 className="truncate text-base font-semibold">{habit.name}</h3>
            <p className="text-xs text-muted-foreground">{t("habits.goalShort", { target: number.format(habit.target), unit })} · {t("habits.insights.since", { date: formatDate(fromDayKey(habit.startDay), { month: "short", year: "numeric" }) })}</p>
          </div>
        </div>
        <select aria-label={t("habits.insights.switchHabit")} value={habit.id} onChange={(event) => onSelect(event.target.value)} className="h-8 max-w-56 rounded-lg border bg-background px-2 text-sm">
          {data.habits.map((item) => <option key={item.id} value={item.id}>{item.emoji} {item.name}</option>)}
        </select>
      </div>
      <div className="grid gap-3 sm:grid-cols-2 xl:grid-cols-4">
        <InsightKpi accent label={t("habits.insights.completionRate")} value={summary.rate === null ? "—" : `${summary.rate}%`} delta={summary.delta} hint={t("habits.insights.metOfDays", { met: summary.met, total: summary.counted })} />
        <InsightKpi label={t("habits.insights.currentStreak")} value={t("counts.day", { count: summary.streaks.current })} hint={t("habits.insights.bestStreakHint", { count: summary.streaks.best })} />
        <InsightKpi label={t("habits.insights.dailyAverage")} value={`${number.format(summary.average)} ${unit}`} hint={t("habits.insights.ofGoal", { rate: Math.round((summary.average / habit.target) * 100) })} />
        <InsightKpi label={t("habits.insights.totalInPeriod")} value={`${number.format(summary.total)} ${unit}`} hint={t("habits.insights.breakdown", { partial: summary.partial, missed: summary.missed })} />
      </div>
      <div className="grid gap-4 xl:grid-cols-[minmax(0,1fr)_320px]">
        <Panel title={t("habits.insights.heatmapTitle")} icon={CalendarDays}><HabitHeatmap habits={[habit]} logs={data.logs} days={days} /></Panel>
        <HabitHighlights highlights={highlights} />
      </div>
      <Panel title={t("habits.insights.amountTitle")} icon={BarChart3}><HabitAmountChart summary={summary} logs={data.logs} days={days} /></Panel>
      <div className="grid gap-4 lg:grid-cols-2">
        <Panel title={t("habits.insights.weekdayTitle")} icon={CalendarRange}><HabitWeekdayChart habits={[habit]} logs={data.logs} days={days} /></Panel>
        <Panel title={t("habits.insights.streaksTitle")} icon={Flame}><HabitStreakList summary={summary} /></Panel>
      </div>
    </div>
  )
}
