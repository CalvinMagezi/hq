// What a card for a note does in this browser: opens the note beside the chat, or as a page in the
// Vault. The choice is per browser, like "Enter sends".
export type PaneMode = 'card' | 'never'

export const PANE_MODES: PaneMode[] = ['card', 'never']
const KEY = 'hq-pane-mode'

export function readPaneMode(store: Pick<Storage, 'getItem'> = localStorage): PaneMode {
  try {
    return store.getItem(KEY) === 'never' ? 'never' : 'card'
  } catch {
    return 'card'
  }
}

export function writePaneMode(mode: PaneMode, store: Pick<Storage, 'setItem'> = localStorage): void {
  try {
    store.setItem(KEY, mode)
  } catch {
    // Blocked storage: the choice lasts until the page is closed.
  }
}
