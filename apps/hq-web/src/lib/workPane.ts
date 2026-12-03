// The pane beside a chat: Needs you, Activity, Tasks and Helpers, one tab showing at a time. It opens by itself
// once per chat, when a request starts waiting and there is room beside the chat; once the person closes it, it stays
// closed in that chat. A note HQ made is read in a Peek and what a reply used in its own sheet, so neither lives here.

export type PaneTab = 'needs' | 'activity' | 'tasks' | 'helpers'

export interface PaneState {
  open: boolean
  tab: PaneTab
}

export const CLOSED_PANE: PaneState = { open: false, tab: 'needs' }

/** The pane is showing the requests: the thread then keeps only a stub for each, so one request never has two Allow buttons. */
export function paneShowsRequests(pane: PaneState): boolean {
  return pane.open && pane.tab === 'needs'
}

const SEEN_KEY = 'hq-pane-auto'

/** Chats whose pane has already opened by itself. A private window or blocked storage reads as none. */
export function readAutoOpened(): string[] {
  try {
    const raw = window.localStorage.getItem(SEEN_KEY)
    const list: unknown = raw ? JSON.parse(raw) : []
    return Array.isArray(list) ? list.filter((x): x is string => typeof x === 'string') : []
  } catch {
    return []
  }
}

export function writeAutoOpened(ids: string[]): void {
  try {
    // A long-lived install would otherwise keep every chat id it ever opened.
    window.localStorage.setItem(SEEN_KEY, JSON.stringify(ids.slice(-200)))
  } catch {
    // Without storage the pane may open once more after a reload, which is harmless.
  }
}

interface AutoOpenInput {
  /** How many requests wait for the person. */
  waiting: number
  /** The pane has room beside the chat; below that it lies over the chat and a stub or card in the thread is the door. */
  docked: boolean
  /** This chat's pane has opened by itself before. */
  already: boolean
}

/** Whether the pane should open now by itself: once per chat, only with a request waiting and room for the pane. */
export function shouldAutoOpen({ waiting, docked, already }: AutoOpenInput): boolean {
  return waiting > 0 && docked && !already
}

/** A Vault note's folder as the card says it: "Vault › Daily" for "Notebooks/Daily/Plan.md". */
export function folderLabel(path: string): string {
  const parts = path.split('/').filter(Boolean)
  const folders = parts.slice(1, -1)
  return ['Vault', ...folders].join(' › ')
}
