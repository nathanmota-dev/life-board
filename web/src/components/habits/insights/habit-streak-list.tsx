import { Flame } from "lucide-react"
import { useTranslation } from "react-i18next"
import { addDays, formatDate, fromDayKey, toDayKey } from "@/lib/dates"
import { cn } from "@/lib/utils"
import type { HabitStreakListProps } from "@/types/habit-insights"

/** The longest runs of the last year, the ongoing one marked. */
export function HabitStreakList({ summary }: HabitStreakListProps) {
  const { t } = useTranslation()
  const runs = summary.streaks.runs.slice(0, 5)
  const best = runs[0]?.length ?? 1
  const format = (day: string) => formatDate(fromDayKey(day), { day: "numeric", month: "short" })
  const yesterday = toDayKey(addDays(new Date(), -1))
  const ongoing = (end: string) => summary.streaks.current > 0 && end >= yesterday

  return (
    <ol className="flex flex-col gap-3">
      {runs.map((run, index) => (
        <li key={run.start} className="flex flex-col gap-1.5">
          <div className="flex items-center justify-between gap-2 text-xs">
            <span className="text-muted-foreground">{index + 1}. {format(run.start)} – {ongoing(run.end) ? t("common.today") : format(run.end)}</span>
            <span className={cn("inline-flex items-center gap-1 font-medium tabular-nums", ongoing(run.end) && "text-primary")}>
              {ongoing(run.end) ? <Flame className="size-3.5" /> : null}{t("counts.day", { count: run.length })}
            </span>
          </div>
          <div className="h-2 overflow-hidden rounded-full bg-muted">
            <div className={cn("h-full rounded-full", ongoing(run.end) ? "bg-primary" : "bg-primary/45")} style={{ width: `${(run.length / best) * 100}%` }} />
          </div>
        </li>
      ))}
      {runs.length === 0 ? <li className="text-sm text-muted-foreground">{t("habits.insights.noStreaks")}</li> : null}
    </ol>
  )
}
