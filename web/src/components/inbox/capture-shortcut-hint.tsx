import { useTranslation } from "react-i18next"
import { useCaptureShortcut } from "@/hooks/use-capture-shortcut"

export function CaptureShortcutHint() {
  const { t } = useTranslation()
  const shortcut = useCaptureShortcut()

  return shortcut ? (
    <p className="mt-2 text-xs text-muted-foreground">
      {t("inbox.shortcutHint", { shortcut })}
    </p>
  ) : null
}
