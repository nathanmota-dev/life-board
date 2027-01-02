import { ArrowDownRight, ArrowUpRight, Minus } from "lucide-react"
import { useTranslation } from "react-i18next"
import { cn } from "@/lib/utils"
import type { InsightDeltaProps, InsightKpiProps } from "@/types/habit-insights"

/** Change in percentage points against the previous period of the same length. */
export function InsightDelta({ value }: InsightDeltaProps) {
  const { t } = useTranslation()
  const Icon = value === null || value === 0 ? Minus : value > 0 ? ArrowUpRight : ArrowDownRight
  return (
    <span title={t("habits.insights.vsPrevious")} className={cn("inline-flex items-center gap-0.5 rounded-md px-1.5 py-0.5 text-xs font-medium tabular-nums",
      value === null || value === 0 ? "bg-muted text-muted-foreground" : value > 0 ? "bg-primary/12 text-primary" : "bg-destructive/12 text-destructive")}>
      <Icon className="size-3" />{value === null ? "—" : `${Math.abs(value)} pp`}
    </span>
  )
}

export function InsightKpi({ label, value, hint, delta, accent }: InsightKpiProps) {
  return (
    <div className={cn("flex min-w-0 flex-col gap-2 rounded-2xl border p-4 shadow-xs", accent ? "border-primary/25 bg-primary/5" : "bg-card")}>
      <div className="flex items-center justify-between gap-2">
        <span className="truncate text-sm text-muted-foreground">{label}</span>
        {delta !== undefined ? <InsightDelta value={delta} /> : null}
      </div>
      <p className={cn("truncate text-2xl font-semibold tracking-tight tabular-nums", accent && "text-primary")}>{value}</p>
      {hint ? <p className="truncate text-xs text-muted-foreground">{hint}</p> : null}
    </div>
  )
}
