import { api } from "@/services/api-client"
import type { OkResponse } from "@/types/api"
import type { GoogleConnectStart, GoogleStatus, GoogleSyncResult } from "@/types/google"
import type { Language } from "@/types/i18n"

export const googleService = {
  status: () => api.get<GoogleStatus>("/google/status"),
  /** `language` picks the text of the page the browser shows after the login. */
  connect: (language: Language) => api.post<GoogleConnectStart>(`/google/connect?language=${language}`),
  cancelConnect: () => api.delete<OkResponse>("/google/connect"),
  disconnect: () => api.delete<OkResponse>("/google/disconnect"),
  sync: () => api.post<GoogleSyncResult>("/google/sync"),
}
