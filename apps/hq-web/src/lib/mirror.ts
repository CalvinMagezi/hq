// The Android app can show another device's HQ whole: a tablet mirroring the phone. It fills the screen
// with no bar of its own, so the way back to the tablet's own HQ is in this page's Settings. The app
// marks the tab (`WebHost.MIRROR_SCRIPT`) and takes the navigation to `LEAVE_MIRROR_PATH` itself.
import { useEffect, useState } from 'react'

export const MIRROR_KEY = 'hq-mirror'
export const LEAVE_MIRROR_PATH = '/__hq/own'

export function isMirrored(): boolean {
  try {
    return window.sessionStorage.getItem(MIRROR_KEY) === '1'
  } catch {
    return false
  }
}

/** True once the page knows it is mirrored; false on the first render, so hydration matches. */
export function useMirrored(): boolean {
  const [mirrored, setMirrored] = useState(false)
  useEffect(() => setMirrored(isMirrored()), [])
  return mirrored
}

/** Tells the app this page offers the way back, so its Back button can behave as on the phone. */
export function useOfferLeaveMirror(): void {
  useEffect(() => {
    if (isMirrored()) document.documentElement.setAttribute('data-mirror', '1')
  }, [])
}

export function leaveMirror(): void {
  window.location.assign(LEAVE_MIRROR_PATH)
}
