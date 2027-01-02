import { useMemo, useState } from "react"
import { FlaskConical } from "lucide-react"
import { useTranslation } from "react-i18next"
import { HabitChipFilter } from "@/components/habits/insights/habit-chip-filter"
import { HabitInsightDetail } from "@/components/habits/insights/habit-insight-detail"
import { HabitInsightOverview } from "@/components/habits/insights/habit-insight-overview"
import { SegmentedControl } from "@/components/shared/segmented-control"
import { PageSection } from "@/components/workspace-ui"
import { lastDays } from "@/lib/dates"
import { habitSummary, INSIGHT_RANGE_DAYS } from "@/lib/habit-insights"
import type { HabitInsightsProps, InsightRange } from "@/types/habit-insights"

/** The Insights tab: an overview of every habit, or one habit's detail when a row is opened. */
export function HabitInsights({ data }: HabitInsightsProps) {
  const { t } = useTranslation()
  const [range, setRange] = useState<InsightRange>("90d")
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [hidden, setHidden] = useState<string[]>([])
  const days = useMemo(() => lastDays(INSIGHT_RANGE_DAYS[range]), [range])
  const summaries = useMemo(() => data.habits.map((habit, index) => habitSummary(habit, index, data.logs, days)), [data, days])
  const selected = summaries.find((summary) => summary.habit.id === selectedId) ?? null
  const visible = summaries.filter((summary) => !hidden.includes(summary.habit.id))
  const toggle = (habitId: string) => setHidden((current) => current.includes(habitId) ? current.filter((id) => id !== habitId)
    : current.length + 1 < data.habits.length ? [...current, habitId] : current)

  return (
    <PageSection>
      <div className="mb-5 flex flex-col gap-3">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h2 className="flex items-center gap-2 text-base font-semibold">
              {selected ? t("habits.insights.detailTitle") : t("habits.insights.title")}
              <span className="inline-flex items-center gap-1 rounded-md border border-dashed px-1.5 py-0.5 text-[11px] font-normal text-muted-foreground"><FlaskConical className="size-3" />{t("habits.insights.preview")}</span>
            </h2>
            <p className="mt-1 text-sm text-muted-foreground">{selected ? t("habits.insights.detailDescription") : t("habits.insights.description")}</p>
          </div>
          <SegmentedControl<InsightRange> label={t("period.label")} value={range} onChange={setRange} options={[
            { value: "30d", label: t("period.month") }, { value: "90d", label: t("habits.insights.range90") }, { value: "year", label: t("habits.insights.rangeYear") },
          ]} />
        </div>
        {selected ? null : <HabitChipFilter habits={data.habits} hidden={hidden} onToggle={toggle} />}
      </div>
      {selected
        ? <HabitInsightDetail data={data} days={days} summary={selected} onBack={() => setSelectedId(null)} onSelect={setSelectedId} />
        : <HabitInsightOverview data={data} days={days} summaries={visible} onOpen={setSelectedId} />}
    </PageSection>
  )
}
