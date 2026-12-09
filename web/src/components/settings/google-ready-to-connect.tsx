import { useTranslation } from "react-i18next"
import { GoogleConnectButton } from "@/components/settings/google-connect-button"
import type { GoogleStatusProps } from "@/types/google"

/** No account yet: Connect opens Google's login in the default browser. */
export function GoogleReadyToConnect({ status }: GoogleStatusProps) {
  const { t } = useTranslation()

  return (
    <div className="flex flex-col gap-4">
      <p className="text-sm text-muted-foreground">{t("settings.google.description")}</p>
      <GoogleConnectButton pending={status.pending} />
    </div>
  )
}
