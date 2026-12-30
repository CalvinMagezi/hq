// Naming the rows of the Terminals page.
import type { TerminalRef, TerminalRow } from './terminalsApi'

/** `?host=laptop&pane=t1&desk=1`: the terminal on show, so a reload or a link returns to it. */
export interface TerminalSearch {
  host?: string
  pane?: string
  desk?: boolean
}

export function readSearch(search: Record<string, unknown>): TerminalSearch {
  const text = (v: unknown) => (typeof v === 'string' && v ? v : typeof v === 'number' ? String(v) : undefined)
  return { host: text(search.host), pane: text(search.pane), desk: search.desk === true || search.desk === 1 || search.desk === '1' ? true : undefined }
}

export const isSame = (row: TerminalRow, ref: TerminalRef) => row.host === ref.host && row.pane === ref.pane && row.desk === ref.desk

/** The program's own title, else what runs there. */
export function titleOf(row: TerminalRow): string {
  return row.title ? `${row.running} · ${row.title}` : row.running
}

/** HQ's note on a computer that did not answer, or null when it is only the transport's error text. */
export function readableNote(note: string | null | undefined): string | null {
  return note && !/unreachable:|^host '/.test(note) ? note : null
}

export function folderName(folder: string): string {
  return folder.split('/').filter(Boolean).pop() ?? folder
}
