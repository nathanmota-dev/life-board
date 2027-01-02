import { useTranslation } from "react-i18next"
import { Bar, BarChart, CartesianGrid, ReferenceLine, XAxis, YAxis } from "recharts"
import { ChartContainer, ChartTooltip, ChartTooltipContent } from "@/components/ui/chart"
import { amountRows } from "@/lib/habit-insights"
import { habitUnit } from "@/lib/habits"
import type { HabitAmountChartProps } from "@/types/habit-insights"

/** Recorded amount against the daily goal line; long ranges show the weekly daily average. */
export function HabitAmountChart({ summary, logs, days }: HabitAmountChartProps) {
  const { t } = useTranslation()
  const { habit } = summary
  const unit = habitUnit(habit.unit)
  const data = amountRows(habit, logs, days)
  const weekly = days.length > 120
  const config = {
    met: { label: t("habits.goalMet"), color: "var(--chart-1)" },
    partial: { label: t("habits.insights.belowGoalLabel"), color: "var(--chart-3)" },
  }
  const top = Math.max(habit.target * 1.2, ...data.map((row) => row.count))

  return (
    <div className="flex flex-col gap-2">
      <p className="text-xs text-muted-foreground">{weekly ? t("habits.insights.amountWeeklyHint", { unit }) : t("habits.insights.amountHint", { unit })}</p>
      <ChartContainer config={config} className="aspect-auto h-64 w-full">
        <BarChart accessibilityLayer data={data} margin={{ left: -8, right: 8, top: 16 }}>
          <CartesianGrid vertical={false} strokeDasharray="4 4" />
          <XAxis dataKey="label" tickLine={false} axisLine={false} tickMargin={8} minTickGap={24} />
          <YAxis domain={[0, Math.ceil(top)]} tickLine={false} axisLine={false} />
          <ChartTooltip cursor={false} content={<ChartTooltipContent formatter={(value, name) => (
            <span className="tabular-nums"><span className="font-medium">{value as number} / {habit.target} {unit}</span> · {config[name as keyof typeof config]?.label}</span>
          )} />} />
          <ReferenceLine y={habit.target} stroke="var(--foreground)" strokeOpacity={0.5} strokeDasharray="6 4"
            label={{ value: t("habits.goalShort", { target: habit.target, unit }), position: "insideTopRight", fontSize: 11, fill: "var(--muted-foreground)" }} />
          <Bar dataKey="met" stackId="amount" fill="var(--color-met)" radius={[4, 4, 0, 0]} maxBarSize={28} />
          <Bar dataKey="partial" stackId="amount" fill="var(--color-partial)" radius={[4, 4, 0, 0]} maxBarSize={28} />
        </BarChart>
      </ChartContainer>
      <div className="flex flex-wrap justify-center gap-4 text-xs text-muted-foreground">
        {Object.entries(config).map(([key, item]) => <span key={key} className="flex items-center gap-1.5"><span className="size-2.5 rounded-sm" style={{ background: item.color }} />{item.label}</span>)}
        <span className="flex items-center gap-1.5"><span className="w-4 border-t border-dashed border-foreground/60" />{t("habits.dailyGoal")}</span>
      </div>
    </div>
  )
}
