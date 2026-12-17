// How wide a note's column reads: a choice kept on this device, set from the note's More menu.

export const NOTE_WIDTHS = ['narrow', 'standard', 'wide', 'full'] as const
export type NoteWidth = (typeof NOTE_WIDTHS)[number]

export const DEFAULT_NOTE_WIDTH: NoteWidth = 'standard'

/** The column's widest size in CSS: the page's own width for Full. */
const CSS_WIDTH: Record<NoteWidth, string> = {
  narrow: '600px',
  standard: '720px',
  wide: '960px',
  full: 'none',
}

export function noteWidthCss(width: NoteWidth): string {
  return CSS_WIDTH[width]
}

export function acceptNoteWidth(v: unknown): boolean {
  return typeof v === 'string' && (NOTE_WIDTHS as readonly string[]).includes(v)
}
