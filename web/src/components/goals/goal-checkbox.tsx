import { useTranslation } from "react-i18next"
import { Checkbox } from "@/components/ui/checkbox"
import { useUpdateGoal } from "@/hooks/queries/use-goals"
import type { GoalCheckboxProps } from "@/types/goal"

/** Completes the goal, or reopens it. */
export function GoalCheckbox({ goal }: GoalCheckboxProps) {
  const { t } = useTranslation()
  const update = useUpdateGoal()
  const done = goal.status === "completed"
  return (
    <Checkbox
      checked={done}
      aria-label={t(done ? "common.reopen" : "common.complete", { title: goal.title })}
      onCheckedChange={(checked) => update.mutate({ id: goal.id, input: { status: checked === true ? "completed" : "active" } })}
      className={"size-[18px] cursor-pointer"}
    />
  )
}
