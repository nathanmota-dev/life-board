import { useQuery } from "@tanstack/react-query"
import { queryKeys } from "@/hooks/queries/query-keys"
import { useInvalidatingMutation } from "@/hooks/queries/use-invalidating-mutation"
import { openExternal } from "@/lib/external"
import { googleStatusInterval } from "@/lib/google"
import { currentLanguage } from "@/lib/i18n"
import { googleService } from "@/services/google-service"

export function useGoogleStatus() {
  return useQuery({
    queryKey: [...queryKeys.google, "status"],
    queryFn: googleService.status,
    refetchInterval: (query) => googleStatusInterval(query.state.data?.pending),
  })
}

/** Starts the login and opens Google's consent page in the default browser. */
export function useConnectGoogle() {
  return useInvalidatingMutation(async () => {
    const { authUrl } = await googleService.connect(currentLanguage())
    openExternal(authUrl)
  }, [queryKeys.google])
}

export function useCancelGoogleConnect() {
  return useInvalidatingMutation(googleService.cancelConnect, [queryKeys.google])
}

/** Disconnecting also removes the imported events, so the calendar reloads. */
export function useDisconnectGoogle() {
  return useInvalidatingMutation(googleService.disconnect, [queryKeys.google, queryKeys.calendar])
}

/** "Sync now": imports the events, then reloads the calendar and the stats. */
export function useSyncGoogle() {
  return useInvalidatingMutation(googleService.sync, [queryKeys.google, queryKeys.calendar])
}
