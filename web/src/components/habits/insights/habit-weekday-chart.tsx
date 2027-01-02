import { useTranslation } from "react-i18next"
import { Bar, BarChart, CartesianGrid, Cell, XAxis, YAxis } from "recharts"
import { ChartContainer, ChartTooltip, ChartTooltipContent } from "@/components/ui/chart"
import { weekdayRates } from "@/lib/habit-insights"
import type { HabitWeekdayChartProps } from "@/types/habit-insights"

/** Completion per weekday; the strongest day is highlighted and the weakest dimmed. */
export function HabitWeekdayChart({ habits, logs, days }: HabitWeekdayChartProps) {
  const { t } = useTranslation()
  const data = weekdayRates(habits, logs, days)
  const rates = data.map((item) => item.rate ?? 0)
  const best = Math.max(...rates)
  const worst = Math.min(...rates)
  const config = { rate: { label: t("habits.insights.completionRate"), color: "var(--chart-1)" } }

  return (
    <div className="flex flex-col gap-2">
      <p className="text-xs text-muted-foreground">{t("habits.insights.weekdayHint")}</p>
      <ChartContainer config={config} className="aspect-auto h-64 w-full">
        <BarChart accessibilityLayer data={data} margin={{ left: -16, right: 8, top: 12 }}>
          <CartesianGrid vertical={false} strokeDasharray="4 4" />
          <XAxis dataKey="label" tickLine={false} axisLine={false} tickMargin={8} />
          <YAxis domain={[0, 100]} ticks={[0, 50, 100]} tickFormatter={(value) => `${value}%`} tickLine={false} axisLine={false} />
          <ChartTooltip cursor={false} content={<ChartTooltipContent formatter={(value) => <span className="font-medium tabular-nums">{t("habits.insights.completionRate")}: {value ?? "—"}%</span>} />} />
          <Bar dataKey="rate" radius={[6, 6, 2, 2]} maxBarSize={36}>
            {data.map((item) => <Cell key={item.weekday} fill="var(--color-rate)" fillOpacity={item.rate === best ? 1 : item.rate === worst ? 0.3 : 0.6} />)}
          </Bar>
        </BarChart>
      </ChartContainer>
    </div>
  )
}
