import { useTranslation } from "react-i18next"
import { GoalQuickAdd } from "@/components/goals/goal-quick-add"
import { GoalRow } from "@/components/goals/goal-row"
import { checklistGroups } from "@/lib/goals"
import type { GoalListProps } from "@/types/goal"

/** Every area with its goals as checkbox lines; empty areas stay so goals can be added to them. */
export function GoalList({ goals, onOpen, onEdit }: GoalListProps) {
  const { t } = useTranslation()
  return (
    <div className="flex flex-col gap-9">
      {checklistGroups(goals).map((group) => (
        <section key={group.domain} aria-label={t(`goalDomains.${group.domain}`)}>
          <h2 className="mb-1.5 px-2 text-lg font-semibold">{t(`goalDomains.${group.domain}`)}</h2>
          <ul>
            {group.goals.map((goal) => (
              <GoalRow key={goal.id} goal={goal} onOpen={onOpen} onEdit={onEdit} />
            ))}
            <GoalQuickAdd domain={group.domain} />
          </ul>
        </section>
      ))}
    </div>
  )
}
