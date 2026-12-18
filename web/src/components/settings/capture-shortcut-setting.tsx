import { useTranslation } from "react-i18next"
import { useCaptureShortcut } from "@/hooks/use-capture-shortcut"

export function CaptureShortcutSetting() {
  const { t } = useTranslation()
  const shortcut = useCaptureShortcut()

  return (
    <div>
      <div className="flex flex-wrap items-baseline justify-between gap-x-4 gap-y-1 text-sm">
        <span>{t("settings.startup.captureShortcut")}</span>
        {shortcut === null && <span className="text-muted-foreground">{t("settings.startup.captureShortcutNone")}</span>}
        {shortcut && <kbd className="min-w-0 break-words text-muted-foreground">{shortcut}</kbd>}
      </div>
      {navigator.userAgent.includes("Linux") && (
        <p className="mt-1 text-xs text-muted-foreground">{t("settings.startup.captureShortcutSystem")}</p>
      )}
    </div>
  )
}
