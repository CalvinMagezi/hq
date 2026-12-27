// The pane beside a chat: the tasks in progress and the helpers this chat watches, one tab at a time. What
// needs the person is in the Inbox. A note HQ made is read in a Peek and what a reply used in its own sheet,
// so neither lives here.

export type PaneTab = 'tasks' | 'helpers'

export interface PaneState {
  open: boolean
  tab: PaneTab
}

export const CLOSED_PANE: PaneState = { open: false, tab: 'tasks' }

/** A Vault note's folder as the card says it: "Vault › Daily" for "Notebooks/Daily/Plan.md". */
export function folderLabel(path: string): string {
  const parts = path.split('/').filter(Boolean)
  const folders = parts.slice(1, -1)
  return ['Vault', ...folders].join(' › ')
}
