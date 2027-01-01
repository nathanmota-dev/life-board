import { useTranslation } from "react-i18next"
import { ChartNoAxesGantt, Eye, EyeOff, List, Plus } from "lucide-react"
import { Button } from "@/components/ui/button"
import type { GoalsHeaderProps } from "@/types/goal"

export function GoalsHeader({ showClosed, onShowClosedChange, layout, onLayoutChange, onNew }: GoalsHeaderProps) {
  const { t } = useTranslation()
  const closedLabel = t(showClosed ? "goals.hideClosed" : "goals.showClosed")
  const layoutLabel = t(layout === "list" ? "goals.timeline" : "goals.list")

  return (
    <header className="mb-10 flex flex-wrap items-center justify-between gap-3 px-2">
      <h1 className="text-3xl font-bold tracking-tight">{t("navigation.goals")}</h1>
      <div className="flex items-center gap-1 text-muted-foreground">
        <Button variant="ghost" size="icon-sm" aria-label={closedLabel} title={closedLabel} onClick={() => onShowClosedChange(!showClosed)}>
          {showClosed ? <Eye /> : <EyeOff />}
        </Button>
        <Button variant="ghost" size="icon-sm" aria-label={layoutLabel} title={layoutLabel} onClick={() => onLayoutChange(layout === "list" ? "timeline" : "list")}>
          {layout === "list" ? <ChartNoAxesGantt /> : <List />}
        </Button>
        <Button variant="ghost" size="sm" onClick={onNew}>
          <Plus />
          {t("goals.newGoal")}
        </Button>
      </div>
    </header>
  )
}
