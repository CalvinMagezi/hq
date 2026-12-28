// Who may go how far with what in the Lockbox, worked out from what HQ answered. HQ itself decides; this
// only says it on the screen (docs/security/LOCKBOX.md, "Levels").

import { clockTime, dayAndTime, daysAgo, displayZone, zoneParts } from './time'
import { isKey, isLogin, siteName, type Access, type Chosen, type KnownTool, type Lockbox, type LockboxCaller, type LockboxItem, type LockboxPermission, type LockboxWho } from './lockboxApi'

export const LEVELS: readonly Access[] = ['off', 'read', 'change', 'act']

/** A level, or `unset` when the owner said nothing and the first use asks them. */
export type Shown = Access | 'unset'

/** One caller as a text to look things up by. */
export const whoKey = (who: LockboxWho): string => JSON.stringify(who)

const same = (a: LockboxWho, b: LockboxWho): boolean => whoKey(a) === whoKey(b)

const holds = (p: LockboxPermission, nowMs: number): boolean => p.until === undefined || nowMs < p.until * 1000

/** The levels a caller can have with an item. A plain key has no Save: HQ cannot tell what a change made with one does. */
export const levelsFor = (caller: LockboxCaller, key: boolean): Access[] =>
  LEVELS.filter((l) => LEVELS.indexOf(l) <= LEVELS.indexOf(caller.max) && !(key && l === 'change'))

/** What holds when the owner said nothing. */
export const unsaid = (caller: LockboxCaller): Shown => (caller.asks ? 'unset' : 'off')

export const levelOf = (box: Lockbox, caller: LockboxCaller, item: string, nowMs: number): Shown =>
  box.permissions.find((p) => p.item === item && same(p.who, caller.who) && holds(p, nowMs))?.access ?? unsaid(caller)

/** The permission that counts now, when it is one that ends. */
export const endingOf = (box: Lockbox, caller: LockboxCaller, item: string, nowMs: number): LockboxPermission | undefined => {
  const now = box.permissions.find((p) => p.item === item && same(p.who, caller.who) && holds(p, nowMs))
  return now?.until === undefined ? undefined : now
}

/** When the level in force ends, as a screen says it: the time today, or the day and the time. */
export const endsAt = (box: Lockbox, caller: LockboxCaller, item: string, nowMs: number): string | undefined => {
  const until = endingOf(box, caller, item, nowMs)?.until
  if (until === undefined) return undefined
  const ms = until * 1000
  return daysAgo(ms, nowMs) === 0 ? clockTime(ms) : dayAndTime(ms, nowMs)
}

/** How long a level the owner picks lasts. */
export type Lasts = 'always' | 'hour' | 'today' | 'week'

/** The same as seconds from now, for HQ to count from its own clock. Today ends at midnight where the owner is. */
export const secondsFor = (lasts: Lasts, nowMs: number, zone: string = displayZone()): number | undefined => {
  if (lasts === 'always') return undefined
  if (lasts === 'hour') return 3600
  if (lasts === 'week') return 7 * 86_400
  const { hour, minute, second } = zoneParts(nowMs, zone)
  return Math.max(60, 86_400 - (hour * 3600 + minute * 60 + second))
}

/**
 * What is left when a level with an end is over: the lasting one below it if there was one, else what
 * holds when the owner said nothing. HQ keeps nothing that goes as far as the level that ends.
 */
export const afterEnd = (box: Lockbox, caller: LockboxCaller, item: string, picked: Access, nowMs: number): Shown => {
  const ending = endingOf(box, caller, item, nowMs)
  const lasting = ending ? ending.then : box.permissions.find((p) => p.item === item && same(p.who, caller.who) && holds(p, nowMs))?.access
  return lasting !== undefined && LEVELS.indexOf(lasting) < LEVELS.indexOf(picked) ? lasting : unsaid(caller)
}

/** Those who may use an item with no further question. */
export const usersOf = (box: Lockbox, item: string, nowMs: number): LockboxCaller[] =>
  (box.callers ?? []).filter((c) => !['off', 'unset'].includes(levelOf(box, c, item, nowMs)))

export const toolsOf = (box: Lockbox): LockboxItem[] => box.items.filter((i) => !isLogin(i))

export const countFor = (box: Lockbox, caller: LockboxCaller, nowMs: number): number =>
  toolsOf(box).filter((i) => !['off', 'unset'].includes(levelOf(box, caller, i.name, nowMs))).length

/** Permissions for somebody with no line of their own: a device, one kind of helper, an app that is gone. */
export const others = (box: Lockbox): LockboxPermission[] =>
  box.permissions.filter((p) => !(box.callers ?? []).some((c) => same(c.who, p.who)))

/**
 * Where the sheet that connects a tool starts: apps the owner connected may look, the rest are off. For a
 * plain key nothing is said, so they ask first. One the owner shut out of everything stays off.
 */
export const startFor = (caller: LockboxCaller, key: boolean): Shown => {
  if (caller.shut_out) return 'off'
  if (key) return unsaid(caller)
  return caller.kind === 'connection' ? 'read' : 'off'
}

/** What to send for the picks: one the owner left unsaid stays unsaid. */
export const chosenFrom = (callers: LockboxCaller[], picks: Record<string, Shown>, key: boolean): Chosen[] =>
  callers.flatMap((c) => {
    const access = picks[whoKey(c.who)] ?? startFor(c, key)
    return access === 'unset' ? [] : [{ who: c.who, access }]
  })

/** Who gets to read what an app reads, by the name it is connected under. */
export function companyOf(name: string): string | null {
  if (/claude|anthropic/i.test(name)) return 'Anthropic'
  if (/chatgpt|openai|codex/i.test(name)) return 'OpenAI'
  if (/gemini|google/i.test(name)) return 'Google'
  return null
}

const host = (url: string): string => siteName(url).split(/[/:]/)[0] ?? ''

/** The tools HQ knows the address of that are not connected yet. */
export const toConnect = (box: Lockbox): KnownTool[] =>
  (box.known_tools ?? []).filter((k) => !box.items.some((i) => !isLogin(i) && !isKey(i) && i.origins.some((o) => host(o) === host(k.url))))

/** A tool the owner has a password for and could connect instead. */
export const insteadOf = (box: Lockbox): KnownTool | undefined =>
  toConnect(box).find((k) => box.items.some((i) => isLogin(i) && i.origins.some((o) => host(o).split('.').includes(k.label.toLowerCase()))))

/** A sign-in under way at a tool: what was there before, and the name of the one being renewed. */
export interface UnderWay {
  before: LockboxItem[]
  again: string
}

/**
 * The sign-in the owner just finished: a new one, or the renewed one if it changed. Another one can change
 * meanwhile (HQ renews them by itself), and that is not it.
 */
export const finishedSince = ({ before, again }: UnderWay, now: LockboxItem[]): string | undefined => {
  const was = (i: LockboxItem) => before.find((b) => b.name === i.name)
  return now.find((i) => i.kind === 'sign_in' && (again === '' ? !was(i) : i.name === again && i.updated_at > (was(i)?.updated_at ?? 0)))?.name
}
