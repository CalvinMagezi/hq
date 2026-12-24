// Whether the daily brief card is folded to one line. Kept in this browser, so it stays folded for the next brief too.

const KEY = 'hq-brief-folded'

export function readBriefFolded(): boolean {
  try {
    return window.localStorage.getItem(KEY) === '1'
  } catch {
    return false
  }
}

export function writeBriefFolded(folded: boolean): void {
  try {
    if (folded) window.localStorage.setItem(KEY, '1')
    else window.localStorage.removeItem(KEY)
  } catch {
    // Without storage the card folds until the page is left.
  }
}
