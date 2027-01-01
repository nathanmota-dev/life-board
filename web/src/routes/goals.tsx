import { useState } from "react"
import { GoalDetailSheet } from "@/components/goals/goal-detail-sheet"
import { GoalFormDialog } from "@/components/goals/goal-form-dialog"
import { GoalList } from "@/components/goals/goal-list"
import { GoalTimeline } from "@/components/goals/goal-timeline"
import { GoalsHeader } from "@/components/goals/goals-header"
import { DataState } from "@/components/shared/data-state"
import { useGoals } from "@/hooks/queries/use-goals"
import { isClosed, readGoalLayout, saveGoalLayout } from "@/lib/goals"
import { cn } from "@/lib/utils"
import type { Goal, GoalDialogState, GoalLayout } from "@/types/goal"

export function GoalsPage() {
  const [showClosed, setShowClosed] = useState(true)
  const [layout, setLayout] = useState<GoalLayout>(readGoalLayout)
  const [openGoalId, setOpenGoalId] = useState<string | null>(null)
  const [dialog, setDialog] = useState<GoalDialogState>({ open: false, goal: null })
  const goals = useGoals()
  const items = goals.data ?? []
  const visible = showClosed ? items : items.filter((goal) => !isClosed(goal))
  const changeLayout = (next: GoalLayout) => {
    setLayout(next)
    saveGoalLayout(next)
  }
  const open = (goal: Goal) => setOpenGoalId(goal.id)
  const edit = (goal: Goal) => setDialog({ open: true, goal })

  return (
    <div className={cn("mx-auto w-full px-6 py-10 sm:py-14", layout === "list" ? "max-w-3xl" : "max-w-6xl")}>
      <GoalsHeader
        showClosed={showClosed}
        onShowClosedChange={setShowClosed}
        layout={layout}
        onLayoutChange={changeLayout}
        onNew={() => setDialog({ open: true, goal: null })}
      />
      <DataState isLoading={goals.isLoading} error={goals.error}>
        {layout === "timeline" ? <GoalTimeline goals={visible} onOpen={open} /> : <GoalList goals={visible} onOpen={open} onEdit={edit} />}
      </DataState>
      <GoalDetailSheet goalId={openGoalId} onClose={() => setOpenGoalId(null)} onEdit={edit} />
      <GoalFormDialog
        key={`${dialog.goal?.id ?? "new"}-${dialog.open}`}
        open={dialog.open}
        goal={dialog.goal}
        onOpenChange={(open) => setDialog((current) => ({ ...current, open }))}
      />
    </div>
  )
}
