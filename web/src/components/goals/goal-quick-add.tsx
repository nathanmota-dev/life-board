import { useTranslation } from "react-i18next"
import { useState } from "react"
import { Plus } from "lucide-react"
import { useCreateGoal } from "@/hooks/queries/use-goals"
import { errorMessage } from "@/lib/format"
import type { GoalQuickAddProps } from "@/types/goal"

/** Type a title and press Enter; the field stays ready for the next goal. */
export function GoalQuickAdd({ domain }: GoalQuickAddProps) {
  const { t } = useTranslation()
  const [title, setTitle] = useState("")
  const create = useCreateGoal()
  const label = t("goals.addToArea", { area: t(`goalDomains.${domain}`) })

  return (
    <li>
      <form
        className="flex items-center gap-3 px-2"
        onSubmit={(event) => {
          event.preventDefault()
          if (title.trim() && !create.isPending) create.mutate({ title: title.trim(), domain }, { onSuccess: () => setTitle("") })
        }}
      >
        <Plus className="size-5 shrink-0 p-0.5 text-muted-foreground" aria-hidden="true" />
        <input
          value={title}
          maxLength={200}
          aria-label={label}
          placeholder={t("goals.addShort")}
          onChange={(event) => setTitle(event.target.value)}
          className="h-11 min-w-0 flex-1 bg-transparent text-sm outline-none placeholder:text-muted-foreground"
        />
      </form>
      {create.error ? <p role="alert" className="px-2 pb-2 text-sm text-destructive">{errorMessage(create.error)}</p> : null}
    </li>
  )
}
