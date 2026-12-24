import { useQuery } from '@tanstack/react-query'
import { HqHttpError } from './hqAuth'
import { listPendingSecrets, PENDING_SECRETS_QUERY_KEY } from './secretsApi'
import { useCatchUp, useRefreshOn } from './useRefreshOn'

/** Fallbacks only: the socket says when something changed. */
export const SECRETS_WAITING_POLL_MS = 30_000
export const SECRETS_IDLE_POLL_MS = 180_000
export const SECRET_EVENTS = ['secret_request_created', 'secret_request_resolved'] as const

const HTTP_UNAUTHORIZED = 401
const HTTP_FORBIDDEN = 403

/** HQ answers this list only to a signed-in owner; an HQ with no web token refuses it every time. */
export const secretsRefused = (error: unknown): boolean =>
  error instanceof HqHttpError && (error.status === HTTP_FORBIDDEN || error.status === HTTP_UNAUTHORIZED)

/** How long until the list is asked for again, or false when asking again cannot help. */
export function secretsPollMs(waiting: number, error: unknown): number | false {
  if (secretsRefused(error)) return false
  return waiting > 0 ? SECRETS_WAITING_POLL_MS : SECRETS_IDLE_POLL_MS
}

/**
 * The secrets a helper waits for, shared by Chat and the Inbox. They are rare and the socket announces each
 * one, so the timer only covers a missed event; a refused list is not asked for again until an event or a
 * reload.
 */
export function usePendingSecrets(enabled: boolean) {
  const query = useQuery({
    queryKey: PENDING_SECRETS_QUERY_KEY,
    queryFn: listPendingSecrets,
    enabled,
    refetchInterval: (q) => secretsPollMs(q.state.data?.length ?? 0, q.state.error),
    refetchOnMount: (q) => !secretsRefused(q.state.error),
    retryOnMount: false,
    retry: false,
  })
  const { refetch } = query
  const again = () => {
    if (enabled) void refetch({ cancelRefetch: false })
  }
  useRefreshOn(SECRET_EVENTS, again)
  useCatchUp(() => {
    if (!secretsRefused(query.error)) again()
  })
  return query
}
