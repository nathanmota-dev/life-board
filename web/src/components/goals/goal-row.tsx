import { useTranslation } from "react-i18next"
import { useState } from "react"
import { ChevronRight } from "lucide-react"
import { GoalCheckbox } from "@/components/goals/goal-checkbox"
import { GoalPriorityFlag } from "@/components/goals/goal-priority-flag"
import { GoalRowMenu } from "@/components/goals/goal-row-menu"
import { GoalRowMilestones } from "@/components/goals/goal-row-milestones"
import { isClosed, shortGoalDate } from "@/lib/goals"
import { cn } from "@/lib/utils"
import type { GoalRowProps } from "@/types/goal"

/** Checkbox and title; the date and the priority stay quiet on the right. */
export function GoalRow({ goal, onOpen, onEdit }: GoalRowProps) {
  const { t } = useTranslation()
  const [expanded, setExpanded] = useState(false)
  const closed = isClosed(goal)
  const milestones = closed ? null : goal.breakdown.milestones

  return (
    <li>
      <div className="group/goal flex min-h-10 items-center gap-3 rounded-lg px-2 hover:bg-muted/50">
        <GoalCheckbox goal={goal} />
        <div className="flex min-w-0 flex-1 items-center gap-2 py-1.5">
          <button
            type="button"
            onClick={() => onOpen(goal)}
            className={cn("min-w-0 cursor-pointer rounded-sm text-left text-base break-words focus-visible:outline-2 focus-visible:outline-ring", closed && "text-muted-foreground line-through")}
          >
            {goal.title}
          </button>
          {milestones ? (
            <button
              type="button"
              aria-expanded={expanded}
              aria-label={t("goals.showMilestones", { title: goal.title })}
              onClick={() => setExpanded(!expanded)}
              className="flex shrink-0 cursor-pointer items-center gap-0.5 rounded-sm text-xs text-muted-foreground tabular-nums hover:text-foreground focus-visible:outline-2 focus-visible:outline-ring"
            >
              {milestones.done}/{milestones.total}
              <ChevronRight className={cn("size-3.5 transition-transform", expanded && "rotate-90")} aria-hidden="true" />
            </button>
          ) : null}
          {goal.status === "paused" || goal.status === "abandoned" ? <span className="shrink-0 text-xs text-muted-foreground">{t(`goalStatuses.${goal.status}`)}</span> : null}
          {goal.risk === "overdue" ? <span className="shrink-0 text-xs text-muted-foreground">{t("goalRisks.overdue")}</span> : null}
        </div>
        {closed ? null : <GoalPriorityFlag goal={goal} />}
        <span className="w-32 shrink-0 text-right whitespace-nowrap text-sm text-muted-foreground max-sm:hidden">{goal.targetAt && !closed ? shortGoalDate(goal.targetAt) : null}</span>
        <div className="opacity-0 group-hover/goal:opacity-100 focus-within:opacity-100 has-data-[state=open]:opacity-100 pointer-coarse:opacity-100">
          <GoalRowMenu goal={goal} onEdit={onEdit} />
        </div>
      </div>
      {expanded && milestones ? <GoalRowMilestones goal={goal} /> : null}
    </li>
  )
}
