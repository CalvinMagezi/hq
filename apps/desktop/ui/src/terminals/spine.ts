// The spine: one list of places for the whole window, with no front or back office. HQ sits at the top,
// the floors (folders, with their helpers) under it, and the rooms at the bottom. Pure; the page only
// draws what this says.
import { t } from '../../../../hq-web/src/strings'
import type { IconName } from './icons'

export type Kind = 'hq' | 'floors' | 'room'

export interface Place {
  /** What the stage shows: `web:/chat`, `terminals`, `hub`, or `fleet` or `tests` (panels of this page). */
  view: string
  label: string
  title: string
  icon: IconName
  kind: Kind
}

export const PLACES: Place[] = [
  { view: 'web:/chat', label: 'HQ', title: 'Talk to HQ (Option Cmd 0)', icon: 'hq', kind: 'hq' },
  { view: 'terminals', label: 'Floors', title: 'Your folders and the helpers working in them', icon: 'floor', kind: 'floors' },
  { view: 'web:/inbox', label: t('place_inbox'), title: 'Everything waiting for your answer (Option Cmd 3)', icon: 'approve', kind: 'room' },
  { view: 'fleet', label: 'Map', title: 'Every helper on this computer', icon: 'map', kind: 'room' },
  { view: 'web:/tasks', label: t('place_tasks'), title: 'The tasks HQ and its helpers are working through', icon: 'ops', kind: 'room' },
  { view: 'web:/notes', label: 'Vault', title: 'Notes and topics (Option Cmd 1)', icon: 'vault', kind: 'room' },
  { view: 'tests', label: 'Test lab', title: 'Browser test runs on this computer', icon: 'testlab', kind: 'room' },
  { view: 'hub', label: 'Building', title: 'This computer, devices, helpers and settings', icon: 'building', kind: 'room' },
]

export const HQ: Place = PLACES[0]
export const ROOMS: Place[] = PLACES.filter((p) => p.kind === 'room')

/** Where a place the stage showed is kept: a note or an inbox item deep inside `/inbox` is still the
 * place `/inbox`. `undefined` for anything that is not one of the places. */
export function placeOf(where: string): Place | undefined {
  const exact = PLACES.find((p) => p.view === where)
  if (exact) return exact
  if (!where.startsWith('web:/')) return undefined
  const first = '/' + where.slice('web:/'.length).split('/')[0]
  const named = PLACES.find((p) => p.view === `web:${first}`)
  if (named) return named
  // The web app's home is HQ's conversation. Its own settings page lights no row. Its helpers page is
  // the helpers HQ started, which live on the floors.
  if (first === '/') return HQ
  if (first === '/helpers') return PLACES.find((p) => p.view === 'terminals')
  return undefined
}

/** The panels of this page that go over the terminals. Not views of the shell. */
export type Panel = 'fleet' | 'tests' | 'shift'

/** What the stage shows, from what the shell says it shows and which of this page's own panels
 * (if any) is over the terminals. */
export function whereIs(shell: string, panel: Panel | null): string {
  return shell === 'terminals' && panel ? panel : shell
}

/** Where `Go to HQ` goes: HQ, or back to where the person was when they are already with HQ. */
export function hqToggle(where: string, before: string): string {
  return placeOf(where) === HQ ? before : HQ.view
}

/** The number on a place's row: Inbox carries how many things wait, nothing else has one. */
export function rowBadge(place: Place, waiting: number): string {
  return place.view === 'web:/inbox' ? badge(waiting) : ''
}

export function badge(waiting: number): string {
  if (waiting <= 0) return ''
  return waiting > 9 ? '9+' : String(waiting)
}
