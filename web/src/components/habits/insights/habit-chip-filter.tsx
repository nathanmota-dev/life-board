import { useTranslation } from "react-i18next"
import { habitColor } from "@/lib/habit-insights"
import { cn } from "@/lib/utils"
import type { HabitChipFilterProps } from "@/types/habit-insights"

/** Toggles which habits the overview adds up and draws. */
export function HabitChipFilter({ habits, hidden, onToggle }: HabitChipFilterProps) {
  const { t } = useTranslation()
  return (
    <div role="group" aria-label={t("habits.insights.compareHabits")} className="flex flex-wrap items-center gap-1.5">
      {habits.map((habit, index) => {
        const active = !hidden.includes(habit.id)
        return (
          <button key={habit.id} type="button" aria-pressed={active} onClick={() => onToggle(habit.id)}
            className={cn("inline-flex h-7 cursor-pointer items-center gap-1.5 rounded-full border px-2.5 text-xs transition-colors focus-visible:outline-2 focus-visible:outline-ring",
              active ? "bg-card text-foreground" : "border-dashed text-muted-foreground opacity-60 hover:opacity-100")}>
            <span className="size-2 rounded-full" style={{ background: active ? habitColor(index) : "var(--muted-foreground)" }} />
            <span>{habit.emoji}</span>{habit.name}
          </button>
        )
      })}
    </div>
  )
}
