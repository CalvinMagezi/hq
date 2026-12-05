import type { HqRead, PinnedNote } from '~/lib/vaultApi'

/** A pin on a trusted pin list shows in the home row up to this many. */
export const PINS_IN_ROW = 4
const NOTEBOOKS = 'Notebooks'
const PROJECTS = 'Projects'
/** The group for pins that live in HQ's own folders, outside Notebooks. */
export const HQ_OWN_GROUP = '_hq'
/** The group for a pin that sits directly in Notebooks. */
export const TOP_GROUP = ''

/** The pins the owner has made theirs. A suggestion waits for Keep or Not now and is not read by HQ. */
export const trustedPins = (notes: readonly PinnedNote[]) => notes.filter((n) => !n.suggestedBy)
export const suggestedPins = (notes: readonly PinnedNote[]) => notes.filter((n) => Boolean(n.suggestedBy))

/**
 * The top project folder of a pin: the folder under `Notebooks/Projects`, or else the first folder
 * under `Notebooks`. A pin straight in Notebooks is `TOP_GROUP`; one outside it is `HQ_OWN_GROUP`.
 */
export function pinGroupName(path: string): string {
  const parts = path.split('/')
  if (parts[0] !== NOTEBOOKS) return HQ_OWN_GROUP
  const folders = parts.slice(1, -1)
  if (folders[0] === PROJECTS && folders.length > 1) return folders[1]
  return folders[0] ?? TOP_GROUP
}

export interface PinGroup {
  /** The name shown, as the first pin in it spells it. */
  name: string
  pins: PinnedNote[]
}

/**
 * Pins grouped by top project folder. Folders that differ only in case (`Agent-HQ`, `agent-hq`)
 * are one group, since a person reads them as one. Groups sort by name, with the unfiled and HQ's
 * own pins last; pins keep the order they came in.
 */
export function groupPins(notes: readonly PinnedNote[]): PinGroup[] {
  const groups = new Map<string, PinGroup>()
  for (const pin of notes) {
    const name = pinGroupName(pin.path)
    const key = name.toLowerCase()
    const g = groups.get(key)
    if (g) g.pins.push(pin)
    else groups.set(key, { name, pins: [pin] })
  }
  const rank = (g: PinGroup) => (g.name === HQ_OWN_GROUP ? 2 : g.name === TOP_GROUP ? 1 : 0)
  return [...groups.values()].sort((a, b) => rank(a) - rank(b) || a.name.localeCompare(b.name))
}

/** Pins HQ reads that the notes list does not carry, for the page's "also reads" section. */
export const unlistedReads = (reads: readonly HqRead[] | undefined) => (reads ?? []).filter((r) => !r.listed)
