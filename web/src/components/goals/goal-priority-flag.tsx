import { useTranslation } from "react-i18next"
import { Flag } from "lucide-react"
import { Button } from "@/components/ui/button"
import { DropdownMenu, DropdownMenuContent, DropdownMenuRadioGroup, DropdownMenuRadioItem, DropdownMenuTrigger } from "@/components/ui/dropdown-menu"
import { useUpdateGoal } from "@/hooks/queries/use-goals"
import { getGoalPriorityOptions } from "@/lib/goals"
import { cn } from "@/lib/utils"
import type { GoalPriority, GoalPriorityFlagProps } from "@/types/goal"

/** Only the high priority takes the accent; goals without one show the flag on hover. */
export function GoalPriorityFlag({ goal }: GoalPriorityFlagProps) {
  const { t } = useTranslation()
  const update = useUpdateGoal()
  const none = goal.priority === "none"
  const label = t(`priorities.${goal.priority}`)

  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button
          variant="ghost"
          size="xs"
          aria-label={t("goals.changePriority", { title: goal.title, priority: label })}
          className={cn(
            "w-20 justify-start font-normal text-muted-foreground",
            none && "opacity-0 group-hover/goal:opacity-100 focus-visible:opacity-100 data-[state=open]:opacity-100",
          )}
        >
          <Flag className={cn(goal.priority === "high" && "fill-primary text-primary")} />
          {none ? null : label}
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end">
        <DropdownMenuRadioGroup value={goal.priority} onValueChange={(priority) => update.mutate({ id: goal.id, input: { priority: priority as GoalPriority } })}>
          {getGoalPriorityOptions().map((option) => (
            <DropdownMenuRadioItem key={option.value} value={option.value}>
              {option.label}
            </DropdownMenuRadioItem>
          ))}
        </DropdownMenuRadioGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  )
}
