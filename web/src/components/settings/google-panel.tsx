import { useTranslation } from "react-i18next"
import { CalendarDays } from "lucide-react"
import { DataState } from "@/components/shared/data-state"
import { GoogleConnected } from "@/components/settings/google-connected"
import { GoogleReadyToConnect } from "@/components/settings/google-ready-to-connect"
import { Panel } from "@/components/workspace-ui"
import { useGoogleStatus } from "@/hooks/queries/use-google"
import type { GoogleStatusProps } from "@/types/google"

function GoogleStatusView({ status }: GoogleStatusProps) {
  const { t } = useTranslation()

  return status.connected || status.reauthRequired ? (
    <GoogleConnected status={status} />
  ) : status.available ? (
    <GoogleReadyToConnect status={status} />
  ) : (
    <p className="text-sm text-muted-foreground">{t("settings.google.unavailable")}</p>
  )
}

export function GooglePanel() {
  const { t } = useTranslation()
  const status = useGoogleStatus()

  return (
    <Panel title={t("settings.google.title")} icon={CalendarDays} className="max-w-2xl">
      <DataState isLoading={status.isLoading} error={status.error}>
        {status.data ? <GoogleStatusView status={status.data} /> : null}
      </DataState>
    </Panel>
  )
}
