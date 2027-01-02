import { CalendarRange, CalendarDays, LineChart, Table2 } from "lucide-react"
import { useTranslation } from "react-i18next"
import { HabitComparisonTable } from "@/components/habits/insights/habit-comparison-table"
import { HabitHeatmap } from "@/components/habits/insights/habit-heatmap"
import { HabitHighlights } from "@/components/habits/insights/habit-highlights"
import { HabitTrendChart } from "@/components/habits/insights/habit-trend-chart"
import { HabitWeekdayChart } from "@/components/habits/insights/habit-weekday-chart"
import { InsightKpi } from "@/components/habits/insights/insight-kpi"
import { Panel } from "@/components/workspace-ui"
import { overviewHighlights, overviewKpis, weekdayRates } from "@/lib/habit-insights"
import type { HabitInsightOverviewProps } from "@/types/habit-insights"

/** Every selected habit together: totals, a calendar heatmap, trends, weekday pattern and a ranking. */
export function HabitInsightOverview({ data, days, summaries, onOpen }: HabitInsightOverviewProps) {
  const { t } = useTranslation()
  const habits = summaries.map((summary) => summary.habit)
  const kpis = overviewKpis(habits, data.logs, days, summaries)
  const highlights = overviewHighlights(summaries, weekdayRates(habits, data.logs, days))

  return (
    <div className="flex flex-col gap-4">
      <div className="grid gap-3 sm:grid-cols-2 xl:grid-cols-4">
        <InsightKpi accent label={t("habits.insights.completionRate")} value={kpis.rate === null ? "—" : `${kpis.rate}%`} delta={kpis.delta} hint={t("habits.insights.completionHint")} />
        <InsightKpi label={t("habits.insights.perfectDays")} value={t("common.ofTotal", { count: kpis.perfectDays, total: kpis.countedDays })} hint={t("habits.insights.perfectDaysHint")} />
        <InsightKpi label={t("habits.insights.longestActive")} value={t("counts.day", { count: kpis.topStreak?.streaks.current ?? 0 })} hint={kpis.topStreak ? `${kpis.topStreak.habit.emoji} ${kpis.topStreak.habit.name}` : undefined} />
        <InsightKpi label={t("habits.insights.mostConsistent")} value={kpis.topHabit ? `${kpis.topHabit.habit.emoji} ${kpis.topHabit.habit.name}` : "—"} hint={kpis.topHabit ? t("habits.insights.ofDaysMet", { rate: kpis.topHabit.rate }) : undefined} />
      </div>
      <div className="grid gap-4 xl:grid-cols-[minmax(0,1fr)_320px]">
        <Panel title={t("habits.insights.heatmapTitle")} icon={CalendarDays}><HabitHeatmap habits={habits} logs={data.logs} days={days} /></Panel>
        <HabitHighlights highlights={highlights} />
      </div>
      <div className="grid gap-4 xl:grid-cols-[minmax(0,2fr)_minmax(0,1fr)]">
        <Panel title={t("habits.insights.trendTitle")} icon={LineChart}><HabitTrendChart summaries={summaries} logs={data.logs} days={days} /></Panel>
        <Panel title={t("habits.insights.weekdayTitle")} icon={CalendarRange}><HabitWeekdayChart habits={habits} logs={data.logs} days={days} /></Panel>
      </div>
      <Panel title={t("habits.insights.compareTitle")} icon={Table2}>
        <p className="mb-4 text-xs text-muted-foreground">{t("habits.insights.compareHint")}</p>
        <HabitComparisonTable summaries={summaries} onOpen={onOpen} />
      </Panel>
    </div>
  )
}
