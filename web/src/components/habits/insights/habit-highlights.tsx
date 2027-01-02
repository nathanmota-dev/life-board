import { Lightbulb, TrendingDown, TrendingUp } from "lucide-react"
import { useTranslation } from "react-i18next"
import { Panel } from "@/components/workspace-ui"
import { cn } from "@/lib/utils"
import type { HabitHighlightsProps } from "@/types/habit-insights"

const ICONS = { positive: TrendingUp, warning: TrendingDown, neutral: Lightbulb }

export function HabitHighlights({ highlights }: HabitHighlightsProps) {
  const { t } = useTranslation()
  return (
    <Panel title={t("habits.insights.highlightsTitle")} icon={Lightbulb}>
      <ul className="flex flex-col gap-2.5">
        {highlights.map((item) => {
          const Icon = ICONS[item.tone]
          return (
            <li key={item.key} className="flex items-start gap-2.5 text-sm">
              <span className={cn("mt-0.5 flex size-6 shrink-0 items-center justify-center rounded-md",
                item.tone === "positive" ? "bg-primary/12 text-primary" : item.tone === "warning" ? "bg-destructive/12 text-destructive" : "bg-muted text-muted-foreground")}>
                <Icon className="size-3.5" />
              </span>
              <span className="leading-relaxed">{t(`habits.insights.highlights.${item.key}`, item.values)}</span>
            </li>
          )
        })}
        {highlights.length === 0 ? <li className="text-sm text-muted-foreground">{t("habits.insights.noHighlights")}</li> : null}
      </ul>
    </Panel>
  )
}
