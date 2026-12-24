import { useCallback, useEffect, useState } from 'react'
import { fetchSkipPermissions, turnOffSkipPermissions, turnOnSkipPermissions, type SkipPermissionsStatus } from './skipPermissionsApi'
import { useRefreshOn } from './useRefreshOn'

const EVENTS = ['skip_permissions:change'] as const
/** A timer read a moment early would still say "on". */
const AFTER_END_MS = 1_000
/** The longest wait a browser timer can hold. */
const MAX_WAIT_MS = 2_147_483_647

export interface SkipPermissions {
  status: SkipPermissionsStatus | null
  busy: boolean
  /** The last call did not reach HQ; nothing changed. */
  failed: boolean
  clearFailed: () => void
  /** Both resolve to false when HQ could not be reached. */
  turnOn(minutes?: number): Promise<boolean>
  turnOff(): Promise<boolean>
}

/** Skip permissions for the chat head. No poll: read on open, on reconnect, on HQ's change event and when its timer runs out. */
export function useSkipPermissions(connected: boolean): SkipPermissions {
  const [status, setStatus] = useState<SkipPermissionsStatus | null>(null)
  const [busy, setBusy] = useState(false)
  const [failed, setFailed] = useState(false)

  const read = useCallback(() => {
    // A dropped connection changes nothing: keep what was last known.
    fetchSkipPermissions()
      .then(setStatus)
      .catch(() => undefined)
  }, [])

  useEffect(() => {
    if (connected) read()
  }, [connected, read])
  useRefreshOn(EVENTS, read)

  const endsAt = status?.active ? status.ends_at : undefined
  useEffect(() => {
    if (!endsAt) return
    const wait = Math.min(Math.max(0, endsAt * 1000 - Date.now()) + AFTER_END_MS, MAX_WAIT_MS)
    const timer = setTimeout(read, wait)
    return () => clearTimeout(timer)
  }, [endsAt, read])

  const call = useCallback((run: () => Promise<SkipPermissionsStatus>) => {
    setBusy(true)
    setFailed(false)
    return run()
      .then((s) => {
        setStatus(s)
        return true
      })
      .catch(() => {
        setFailed(true)
        return false
      })
      .finally(() => setBusy(false))
  }, [])

  return {
    status,
    busy,
    failed,
    clearFailed: useCallback(() => setFailed(false), []),
    turnOn: (minutes) => call(() => turnOnSkipPermissions(minutes)),
    turnOff: () => call(turnOffSkipPermissions),
  }
}
