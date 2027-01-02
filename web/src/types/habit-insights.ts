export type HabitsView = "today" | "insights"

export type InsightRange = "30d" | "90d" | "year"

/** A habit as the insights view sees it; `startDay` is the first tracked day key. */
export type InsightHabit = { id: string; name: string; emoji: string; unit: string; target: number; startDay: string }

export type InsightLog = { habitId: string; day: string; count: number; target: number }

export type InsightLogIndex = Map<string, InsightLog>

export type InsightData = { habits: InsightHabit[]; logs: InsightLogIndex }

/** One habit on one day. Today counts toward rates only once its goal is met. */
export type InsightDay = { day: string; count: number; target: number; ratio: number; tracked: boolean; counted: boolean; done: boolean }

export type InsightStripStatus = "done" | "partial" | "missed" | "off"

export type InsightCompletion = { rate: number | null; met: number; partial: number; missed: number; counted: number }

export type StreakRun = { start: string; end: string; length: number }

export type HabitStreaks = { current: number; best: number; runs: StreakRun[] }

export type HabitSummary = InsightCompletion & {
  habit: InsightHabit
  color: string
  previousRate: number | null
  delta: number | null
  streaks: HabitStreaks
  average: number
  total: number
  strip: { day: string; status: InsightStripStatus }[]
}

export type HeatmapCell = { day: string; level: number; inRange: boolean; met: number; tracked: number; count: number; target: number }

export type HeatmapWeek = { key: string; month: string | null; cells: HeatmapCell[] }

export type WeekdayRate = { weekday: number; label: string; rate: number | null }

export type TrendRow = { day: string; label: string } & Record<string, number | string | null>

export type AmountRow = { day: string; label: string; count: number; target: number; met: number | null; partial: number | null }

export type InsightTone = "positive" | "warning" | "neutral"

export type InsightHighlightKey = "topHabit" | "improving" | "slipping" | "bestWeekday" | "worstWeekday" | "bestStreak" | "habitImproving" | "habitSlipping" | "belowGoal"

export type InsightHighlight = { key: InsightHighlightKey; tone: InsightTone; values: Record<string, string | number> }

export type InsightOverviewKpis = { rate: number | null; delta: number | null; perfectDays: number; countedDays: number; topStreak: HabitSummary | null; topHabit: HabitSummary | null }

// Component props

export type HabitInsightsProps = { data: InsightData }

export type HabitInsightOverviewProps = { data: InsightData; days: string[]; summaries: HabitSummary[]; onOpen: (habitId: string) => void }

export type HabitInsightDetailProps = { data: InsightData; days: string[]; summary: HabitSummary; onBack: () => void; onSelect: (habitId: string) => void }

export type InsightKpiProps = { label: string; value: string; hint?: string; delta?: number | null; accent?: boolean }

export type HabitHeatmapProps = { habits: InsightHabit[]; logs: InsightLogIndex; days: string[] }

export type HabitHeatmapCellProps = { cell: HeatmapCell; habits: InsightHabit[] }

export type HabitTrendChartProps = { summaries: HabitSummary[]; logs: InsightLogIndex; days: string[] }

export type HabitWeekdayChartProps = { habits: InsightHabit[]; logs: InsightLogIndex; days: string[] }

export type HabitComparisonTableProps = { summaries: HabitSummary[]; onOpen: (habitId: string) => void }

export type HabitAmountChartProps = { summary: HabitSummary; logs: InsightLogIndex; days: string[] }

export type HabitStreakListProps = { summary: HabitSummary }

export type HabitHighlightsProps = { highlights: InsightHighlight[] }

export type HabitChipFilterProps = { habits: InsightHabit[]; hidden: string[]; onToggle: (habitId: string) => void }

export type InsightDeltaProps = { value: number | null }
