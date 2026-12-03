// The first few stars on a device say where the message went, so a person who has never opened the Shelf finds out.
// The count lives in this browser's own storage and goes nowhere else.

export const STAR_TOAST_LIMIT = 3
const KEY = 'hq-star-toasts'

/** How many times the toast has been shown on this device. Blocked storage reads as the limit, so it never nags. */
export function starToastsShown(): number {
  try {
    const raw = window.localStorage.getItem(KEY)
    const n = raw === null ? 0 : Number.parseInt(raw, 10)
    return Number.isFinite(n) && n >= 0 ? n : 0
  } catch {
    return STAR_TOAST_LIMIT
  }
}

/** Whether this star should say where the message went: only the first three on this device. */
export function nextStarToast(): boolean {
  return starToastsShown() < STAR_TOAST_LIMIT
}

export function rememberStarToast(): void {
  try {
    window.localStorage.setItem(KEY, String(starToastsShown() + 1))
  } catch {
    // Without storage the toast is skipped above, so there is nothing to count.
  }
}
