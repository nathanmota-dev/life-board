import { useTranslation } from "react-i18next"
import { Ban, Pause, Pencil, Play, Trash2 } from "lucide-react"
import { RowActions } from "@/components/shared/row-actions"
import { useRemoveGoal, useUpdateGoal } from "@/hooks/queries/use-goals"
import { isClosed } from "@/lib/goals"
import type { GoalRowMenuProps, GoalUpdate } from "@/types/goal"

export function GoalRowMenu({ goal, onEdit }: GoalRowMenuProps) {
  const { t } = useTranslation()
  const update = useUpdateGoal()
  const remove = useRemoveGoal()
  const save = (input: GoalUpdate) => update.mutate({ id: goal.id, input })

  return (
    <RowActions
      label={t("common.itemActions", { title: goal.title })}
      actions={[
        { label: t("common.edit"), icon: Pencil, onSelect: () => onEdit(goal) },
        goal.status === "active"
          ? { label: t("goals.pause"), icon: Pause, onSelect: () => save({ status: "paused" }) }
          : { label: t("goals.resume"), icon: Play, onSelect: () => save({ status: "active" }) },
        ...(isClosed(goal) ? [] : [{ label: t("goals.abandon"), icon: Ban, onSelect: () => save({ status: "abandoned" }) }]),
        { label: t("common.delete"), icon: Trash2, destructive: true, onSelect: () => remove.mutate(goal.id) },
      ]}
    />
  )
}
