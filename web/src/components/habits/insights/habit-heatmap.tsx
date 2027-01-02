import { useTranslation } from "react-i18next"
import { formatDate, fromDayKey } from "@/lib/dates"
import { heatmap } from "@/lib/habit-insights"
import { habitUnit } from "@/lib/habits"
import { cn } from "@/lib/utils"
import type { HabitHeatmapCellProps, HabitHeatmapProps } from "@/types/habit-insights"

const LEVELS = ["bg-muted", "bg-primary/25", "bg-primary/50", "bg-primary/75", "bg-primary"]

function HabitHeatmapCell({ cell, habits }: HabitHeatmapCellProps) {
  const { t } = useTranslation()
  const date = formatDate(fromDayKey(cell.day), { weekday: "short", day: "numeric", month: "short" })
  const single = habits.length === 1 ? habits[0] : null
  const detail = cell.level < 0 ? t("habits.notTracked")
    : single ? `${cell.count} / ${cell.target} ${habitUnit(single.unit)}`
      : t("habits.insights.goalsMetOf", { count: cell.met, total: cell.tracked })
  return (
    <span role="img" aria-label={`${date} · ${detail}`} title={`${date} · ${detail}`}
      className={cn("aspect-square w-full rounded-[3px]", !cell.inRange ? "invisible" : cell.level < 0 ? "border border-dashed" : LEVELS[cell.level])} />
  )
}

/** One square per day, darker as more of the goal was reached. */
export function HabitHeatmap({ habits, logs, days }: HabitHeatmapProps) {
  const { t } = useTranslation()
  const weeks = heatmap(habits, logs, days)
  const labels = weeks[0]?.cells.map((cell, index) => (index % 2 === 1 ? formatDate(fromDayKey(cell.day), { weekday: "short" }) : "")) ?? []

  return (
    <div className="flex flex-col gap-3">
      <div className="overflow-x-auto pb-1">
        <div className="flex gap-2" style={{ minWidth: weeks.length * 13 + 40, maxWidth: weeks.length * 30 + 40 }}>
          <div className="grid shrink-0 grid-rows-[auto_repeat(7,minmax(0,1fr))] gap-[3px] pr-1 text-[10px] text-muted-foreground">
            <span className="h-4" />
            {labels.map((label, index) => <span key={index} className="flex items-center leading-none">{label}</span>)}
          </div>
          <div className="grid flex-1 gap-[3px]" style={{ gridTemplateColumns: `repeat(${weeks.length}, minmax(0, 1fr))` }}>
            {weeks.map((week) => (
              <div key={week.key} className="grid grid-rows-[auto_repeat(7,auto)] gap-[3px]">
                <span className="h-4 overflow-visible text-[10px] whitespace-nowrap text-muted-foreground">{week.month ?? ""}</span>
                {week.cells.map((cell) => <HabitHeatmapCell key={cell.day} cell={cell} habits={habits} />)}
              </div>
            ))}
          </div>
        </div>
      </div>
      <div className="flex flex-wrap items-center justify-between gap-3 text-xs text-muted-foreground">
        <span>{habits.length === 1 ? t("habits.insights.heatmapSingleHint") : t("habits.insights.heatmapHint")}</span>
        <span className="flex items-center gap-1">
          {t("habits.insights.less")}
          {LEVELS.map((level) => <span key={level} className={cn("size-3 rounded-[3px]", level)} />)}
          {t("habits.insights.more")}
        </span>
      </div>
    </div>
  )
}
