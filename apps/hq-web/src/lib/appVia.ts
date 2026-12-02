/**
 * Which app is writing a chat message, sent with it so the one chat can say where each message came
 * from. Display only: HQ grants nothing on it and keeps anything it does not know as `web`.
 *
 * The desktop app runs this page in a Tauri window, which defines `__TAURI_INTERNALS__`. A page the
 * desktop app loads from a remote HQ may not get it and then reads as the web app (guess, not
 * checked against a desktop build).
 */
export function appVia(win: unknown = typeof window === 'undefined' ? undefined : window): 'web' | 'desktop' {
  return win && typeof win === 'object' && '__TAURI_INTERNALS__' in win ? 'desktop' : 'web'
}
