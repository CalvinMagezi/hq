// The macOS app saves a file the page downloads into Downloads and then dispatches this window
// event with how it went. The page cannot call the app, so this event is the whole channel.

import { t } from '~/strings'
import { toastAlert, toastNotice, useToasts } from './toast'

export const DESKTOP_DOWNLOAD_EVENT = 'hq-desktop-download'

export interface DesktopDownload {
  name: string
  path: string
  success: boolean
  /** The app can open this file or show it in Finder (an older app says nothing). */
  actions: boolean
}

/** Kinds of file the app opens in their own program. Anything else can only be shown in Finder. */
const OPENABLE = ['docx', 'xlsx', 'pptx', 'pdf', 'png', 'jpg', 'jpeg', 'gif', 'webp', 'csv', 'md', 'txt']

/** Whether Open is offered for this file name. The app checks the same list again. */
export function canOpenFile(name: string): boolean {
  const dot = name.lastIndexOf('.')
  return dot > 0 && OPENABLE.includes(name.slice(dot + 1).toLowerCase())
}

/** The address the app watches for: moving the window here opens or reveals a file it saved itself. */
export function fileActionUrl(action: 'open' | 'reveal', path: string): string {
  return `hq-desktop://${action}?path=${encodeURIComponent(path)}`
}

/** The event's detail as a download result, or null when it is not shaped like one. */
export function parseDesktopDownload(detail: unknown): DesktopDownload | null {
  if (typeof detail !== 'object' || detail === null) return null
  const d = detail as Record<string, unknown>
  if (typeof d.success !== 'boolean') return null
  return {
    name: typeof d.name === 'string' ? d.name : '',
    path: typeof d.path === 'string' ? d.path : '',
    success: d.success,
    actions: d.actions === true,
  }
}

/** The toast text for one finished download: the file name on success, a plain failure otherwise. The shell offers no way to reveal the file, so none is promised. */
export function desktopDownloadText(result: DesktopDownload): { text: string; ok: boolean } {
  if (result.success && result.name) {
    return { text: t('note_export_saved', { name: result.name }), ok: true }
  }
  const text = result.name ? t('note_export_save_failed', { name: result.name }) : t('note_export_save_failed_unnamed')
  return { text, ok: false }
}

/** Shows the toast for one event; ignores an event that is not a download result. */
export function handleDesktopDownload(
  event: Event,
  show: {
    notice: (text: string) => void
    alert: (text: string) => void
    /** A saved file the app can open: the toast gets Open (when the kind allows) and Show in Finder. */
    saved?: (text: string, result: DesktopDownload) => void
  } = { notice: toastNotice, alert: toastAlert, saved: savedToast },
): void {
  const result = parseDesktopDownload((event as CustomEvent).detail)
  if (!result) return
  const { text, ok } = desktopDownloadText(result)
  if (!ok) show.alert(text)
  else if (result.actions && result.path && show.saved) show.saved(text, result)
  else show.notice(text)
}

/** Moves the window to an address the app watches for; the app swallows it and the page stays. */
function ask(url: string): void {
  window.location.assign(url)
}

function savedToast(text: string, result: DesktopDownload, go: (url: string) => void = ask): void {
  const show = { label: t('file_show_in_finder'), run: () => go(fileActionUrl('reveal', result.path)) }
  const open = { label: t('file_open_it'), run: () => go(fileActionUrl('open', result.path)) }
  const [first, second] = canOpenFile(result.name) ? [open, show] : [show, undefined]
  useToasts.getState().push({ text, kind: 'status', action: first, action2: second })
}

export { savedToast }

/** Starts listening on the window; returns the function that stops. */
export function listenForDesktopDownloads(target: Pick<Window, 'addEventListener' | 'removeEventListener'> = window): () => void {
  const on = (event: Event) => handleDesktopDownload(event)
  target.addEventListener(DESKTOP_DOWNLOAD_EVENT, on)
  return () => target.removeEventListener(DESKTOP_DOWNLOAD_EVENT, on)
}
