import { useTranslation } from "react-i18next"
import { CartesianGrid, Line, LineChart, XAxis, YAxis } from "recharts"
import { ChartContainer, ChartTooltip, ChartTooltipContent, type ChartConfig } from "@/components/ui/chart"
import { trendRows } from "@/lib/habit-insights"
import type { HabitTrendChartProps } from "@/types/habit-insights"

/** Rolling 7-day completion per habit, so each line shows whether a habit is settling in or fading. */
export function HabitTrendChart({ summaries, logs, days }: HabitTrendChartProps) {
  const { t } = useTranslation()
  const config: ChartConfig = Object.fromEntries(summaries.map((summary) => [summary.habit.id, { label: `${summary.habit.emoji} ${summary.habit.name}`, color: summary.color }]))
  const data = trendRows(summaries.map((summary) => summary.habit), logs, days)

  return (
    <div className="flex flex-col gap-2">
      <p className="text-xs text-muted-foreground">{t("habits.insights.trendHint")}</p>
      <ChartContainer config={config} className="aspect-auto h-64 w-full">
        <LineChart accessibilityLayer data={data} margin={{ left: -16, right: 8, top: 12 }}>
          <CartesianGrid vertical={false} strokeDasharray="4 4" />
          <XAxis dataKey="label" tickLine={false} axisLine={false} tickMargin={8} minTickGap={28} />
          <YAxis domain={[0, 100]} ticks={[0, 25, 50, 75, 100]} tickFormatter={(value) => `${value}%`} tickLine={false} axisLine={false} />
          <ChartTooltip cursor={false} content={<ChartTooltipContent formatter={(value, name) => (
            <div className="flex w-full items-center justify-between gap-3">
              <span className="flex items-center gap-1.5"><span className="size-2 rounded-full" style={{ background: `var(--color-${name})` }} />{config[name as string]?.label}</span>
              <span className="font-medium tabular-nums">{value ?? "—"}%</span>
            </div>
          )} />} />
          {summaries.map((summary) => <Line key={summary.habit.id} dataKey={summary.habit.id} type="monotone" stroke={`var(--color-${summary.habit.id})`} strokeWidth={2} dot={false} connectNulls />)}
        </LineChart>
      </ChartContainer>
    </div>
  )
}
