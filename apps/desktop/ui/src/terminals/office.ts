// Front office and back office: which of the app's places belong to which, and where each office
// takes the person when they switch to it. Pure; the page only draws what this says.
//
// Front office is where the person talks to HQ and reads what it knows: Chat, Needs you, Notes and
// topics. Back office is where work runs: the terminals (spaces, agents, helpers), Tasks, Browser
// tests, and This computer. A place is in exactly one office, so the office on show is always
// worked out from the place on show and there is nothing else to keep in step.
import type { IconName } from './icons'

export type Office = 'front' | 'back'

export interface Place {
  /** What the stage shows: `web:/chat`, `terminals`, `hub`, or `fleet` or `tests` (panels of this page). */
  view: string
  label: string
  title: string
  icon: IconName
  office: Office
}

export const PLACES: Place[] = [
  { view: 'web:/chat', label: 'Chat', title: 'Chat (Option Cmd 2)', icon: 'chat', office: 'front' },
  { view: 'web:/inbox', label: 'Needs you', title: 'Needs you (Option Cmd 3)', icon: 'bell', office: 'front' },
  { view: 'web:/notes', label: 'Notes and topics', title: 'Notes and topics (Option Cmd 1)', icon: 'notes', office: 'front' },
  { view: 'fleet', label: 'Overview', title: 'Everything that runs on this computer, and what needs you', icon: 'overview', office: 'back' },
  { view: 'terminals', label: 'Terminals', title: 'Spaces, agents and helpers on this computer', icon: 'terminal', office: 'back' },
  { view: 'web:/tasks', label: 'Tasks', title: 'The tasks HQ and its helpers are working through', icon: 'tasks', office: 'back' },
  { view: 'tests', label: 'Browser tests', title: 'Browser test runs on this computer', icon: 'globe', office: 'back' },
  { view: 'hub', label: 'This computer', title: 'Pairing, helpers and settings of this computer', icon: 'computer', office: 'back' },
]

export const OFFICES: Array<{ office: Office; label: string; title: string }> = [
  { office: 'front', label: 'Front office', title: 'Chat, Needs you, Notes and topics' },
  { office: 'back', label: 'Back office', title: 'Terminals, tasks, browser tests and this computer' },
]

export function placesFor(office: Office): Place[] {
  return PLACES.filter((p) => p.office === office)
}

/** Where a place the stage showed is kept: a note or an inbox item deep inside `/inbox` is still the
 * place `/inbox`. `undefined` for anything that is not one of the places. */
export function placeOf(where: string): Place | undefined {
  const exact = PLACES.find((p) => p.view === where)
  if (exact) return exact
  if (!where.startsWith('web:/')) return undefined
  const first = '/' + where.slice('web:/'.length).split('/')[0]
  const named = PLACES.find((p) => p.view === `web:${first}`)
  if (named) return named
  // The web app's home is Chat's. Its settings (the gear in its own header) are in the front office
  // but no row of the sidebar: lighting Chat there said the opposite of the page's own title. Its
  // helpers page is the Terminals' Helpers section drawn by the web app.
  if (first === '/') return PLACES[0]
  if (first === '/helpers') return PLACES.find((p) => p.view === 'terminals')
  return undefined
}

/** The office a place is in. A page of the web app that is not listed is the front office's, as the
 * web app is HQ's face. */
export function officeOf(where: string): Office {
  return placeOf(where)?.office ?? (where.startsWith('web:') ? 'front' : 'back')
}

/** The panels of this page that go over the terminals. They are places of the back office, but not
 * views of the shell. */
export type Panel = 'fleet' | 'tests'

/** What the stage shows, from what the shell says it shows and which of this page's own panels
 * (if any) is over the terminals. */
export function whereIs(shell: string, panel: Panel | null): string {
  return shell === 'terminals' && panel ? panel : shell
}

/** Where each office last was, so switching back lands where the person left. */
export interface Memory {
  front: string
  back: string
}

export const FIRST: Memory = { front: 'web:/chat', back: 'fleet' }

/** `mem` after the person was at `where`. A place that is not one of the list leaves it alone. */
export function remember(mem: Memory, where: string): Memory {
  const place = placeOf(where)
  if (!place) return mem
  return mem[place.office] === place.view ? mem : { ...mem, [place.office]: place.view }
}

/** The place to show when switching to `office`. */
export function landing(mem: Memory, office: Office): string {
  return mem[office]
}

/** Where `Switch office` goes from `where`: the other office, at the place it last held. */
export function other(mem: Memory, where: string): string {
  return landing(mem, officeOf(where) === 'front' ? 'back' : 'front')
}

const KEY = 'hq.offices'

export function parse(text: string | null | undefined): Memory {
  try {
    const v = JSON.parse(text ?? '') as Partial<Memory>
    const keep = (value: unknown, office: Office, fallback: string) => {
      const place = typeof value === 'string' ? PLACES.find((p) => p.view === value) : undefined
      return place && place.office === office ? place.view : fallback
    }
    return { front: keep(v.front, 'front', FIRST.front), back: keep(v.back, 'back', FIRST.back) }
  } catch {
    return { ...FIRST }
  }
}

export function load(store: Pick<Storage, 'getItem'>): Memory {
  try {
    return parse(store.getItem(KEY))
  } catch {
    return parse(null)
  }
}

export function save(store: Pick<Storage, 'setItem'>, mem: Memory): void {
  try {
    store.setItem(KEY, JSON.stringify(mem))
  } catch {
    // Storage may be full or off; the offices then start at their first places next time.
  }
}

/** The small count on the Back office switch while the person is in the front office: how many
 * agents and helpers wait for them. Nothing when none does. */
/** The number on a place's row: HQ's Needs you carries how many things wait, nothing else has one. */
export function rowBadge(place: Place, waiting: number): string {
  return place.view === 'web:/inbox' ? backBadge(waiting) : ''
}

export function backBadge(waiting: number): string {
  if (waiting <= 0) return ''
  return waiting > 9 ? '9+' : String(waiting)
}
