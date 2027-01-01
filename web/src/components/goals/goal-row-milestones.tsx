import { useTranslation } from "react-i18next"
import { DataState } from "@/components/shared/data-state"
import { Checkbox } from "@/components/ui/checkbox"
import { useGoal, useUpdateMilestone } from "@/hooks/queries/use-goals"
import { cn } from "@/lib/utils"
import type { GoalRowMilestonesProps } from "@/types/goal"

/** The goal's milestones, checked off without leaving the list. */
export function GoalRowMilestones({ goal }: GoalRowMilestonesProps) {
  const { t } = useTranslation()
  const detail = useGoal(goal.id)
  const update = useUpdateMilestone()

  return (
    <div className="pb-3 pl-10">
      <DataState isLoading={detail.isLoading} error={detail.error} loading={<p className="text-sm text-muted-foreground">{t("common.loadingEllipsis")}</p>}>
        <ul className="flex flex-col">
          {(detail.data?.milestones ?? []).map((milestone) => (
            <li key={milestone.id}>
              <label className="flex cursor-pointer items-center gap-2.5 rounded-md px-1 py-1.5 text-sm hover:bg-muted/40">
                <Checkbox
                  checked={milestone.completedAt !== null}
                  onCheckedChange={(checked) =>
                    update.mutate({ goalId: goal.id, milestoneId: milestone.id, input: { completedAt: checked === true ? new Date().toISOString() : null } })
                  }
                />
                <span className={cn("min-w-0 break-words", milestone.completedAt && "text-muted-foreground line-through")}>{milestone.title}</span>
              </label>
            </li>
          ))}
        </ul>
      </DataState>
    </div>
  )
}
