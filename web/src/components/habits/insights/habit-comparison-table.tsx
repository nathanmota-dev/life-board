import { ChevronRight, Flame } from "lucide-react"
import { useTranslation } from "react-i18next"
import { InsightDelta } from "@/components/habits/insights/insight-kpi"
import { formatDate, fromDayKey } from "@/lib/dates"
import { cn } from "@/lib/utils"
import type { HabitComparisonTableProps } from "@/types/habit-insights"

const STRIP = { done: "bg-primary", partial: "bg-primary/40", missed: "bg-muted", off: "bg-transparent border border-dashed" }

/** One row per habit, best first; a row opens that habit's detail. */
export function HabitComparisonTable({ summaries, onOpen }: HabitComparisonTableProps) {
  const { t } = useTranslation()
  const rows = [...summaries].sort((a, b) => (b.rate ?? -1) - (a.rate ?? -1))

  return (
    <div className="overflow-x-auto rounded-xl border">
      <table className="w-full min-w-[720px] text-left text-sm">
        <caption className="sr-only">{t("habits.insights.compareTitle")}</caption>
        <thead className="bg-card text-xs text-muted-foreground">
          <tr>
            <th scope="col" className="border-b px-4 py-3 font-medium">{t("habits.habit")}</th>
            <th scope="col" className="w-56 border-b px-3 py-3 font-medium">{t("habits.insights.completionRate")}</th>
            <th scope="col" className="border-b px-3 py-3 font-medium">{t("habits.insights.currentStreak")}</th>
            <th scope="col" className="border-b px-3 py-3 font-medium">{t("habits.insights.bestStreak")}</th>
            <th scope="col" className="border-b px-3 py-3 font-medium">{t("habits.insights.last30")}</th>
            <th scope="col" className="w-10 border-b px-3 py-3"><span className="sr-only">{t("common.open")}</span></th>
          </tr>
        </thead>
        <tbody>
          {rows.map((summary) => (
            <tr key={summary.habit.id} onClick={() => onOpen(summary.habit.id)} className="group cursor-pointer border-b transition-colors last:border-b-0 hover:bg-muted/30">
              <th scope="row" className="px-4 py-3 font-normal">
                <button type="button" onClick={(event) => { event.stopPropagation(); onOpen(summary.habit.id) }}
                  className="flex cursor-pointer items-center gap-2.5 text-left focus-visible:outline-2 focus-visible:outline-ring"
                  aria-label={t("habits.insights.openHabit", { name: summary.habit.name })}>
                  <span className="flex size-8 items-center justify-center rounded-lg bg-muted text-base">{summary.habit.emoji}</span>
                  <span className="min-w-0">
                    <span className="flex items-center gap-1.5 font-medium"><span className="size-2 rounded-full" style={{ background: summary.color }} />{summary.habit.name}</span>
                    <span className="text-xs text-muted-foreground">{t("habits.insights.metOfDays", { met: summary.met, total: summary.counted })}</span>
                  </span>
                </button>
              </th>
              <td className="px-3 py-3">
                <div className="flex items-center gap-2">
                  <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-muted"><div className="h-full rounded-full" style={{ width: `${summary.rate ?? 0}%`, background: summary.color }} /></div>
                  <span className="w-10 text-right font-medium tabular-nums">{summary.rate ?? "—"}%</span>
                  <InsightDelta value={summary.delta} />
                </div>
              </td>
              <td className="px-3 py-3 tabular-nums">
                <span className={cn("inline-flex items-center gap-1", summary.streaks.current > 0 ? "text-primary" : "text-muted-foreground")}>
                  <Flame className="size-3.5" />{t("counts.day", { count: summary.streaks.current })}
                </span>
              </td>
              <td className="px-3 py-3 text-muted-foreground tabular-nums">{t("counts.day", { count: summary.streaks.best })}</td>
              <td className="px-3 py-3">
                <div className="flex gap-[2px]">
                  {summary.strip.map((entry) => <span key={entry.day} title={formatDate(fromDayKey(entry.day))} className={cn("h-4 w-1.5 rounded-[2px]", STRIP[entry.status])} />)}
                </div>
              </td>
              <td className="px-3 py-3 text-muted-foreground"><ChevronRight className="size-4 transition-transform group-hover:translate-x-0.5" /></td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  )
}
