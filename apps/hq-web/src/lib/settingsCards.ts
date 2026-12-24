// Settings in chat (docs/SETTINGS_CARDS.md). A reply names its cards by id (`meta.settings_cards`); everything else on a card, its
// rows, its choices and its values, comes from HQ when the card is drawn, so nothing a model wrote can reach a button.

import { HqHttpError, hqJson } from './hqAuth'
import type { SettingsPath } from './settingsGroups'

export interface CardChoice {
  value: string
  label: string
}

export type CardControl =
  | { type: 'switch' }
  | { type: 'choice'; options: CardChoice[] }
  | { type: 'stepper'; min: number; max: number; step: number; unit: string }

export type CardValue = boolean | string | number | null

export interface CardRow {
  key: string
  label: string
  detail?: string
  control: CardControl
  value: CardValue
}

export interface SettingsCard {
  id: string
  title: string
  rows: CardRow[]
  note?: string
  /** The Settings page for everything the card leaves out, as the phone's `hq://settings/<name>` link. */
  more: string
}

/** What puts a change back: the same row, the old value, and what the row must still read for it to apply. */
export interface CardUndo {
  key: string
  value: CardValue
  expect: CardValue
}

export interface CardApplied {
  card: SettingsCard
  summary: string
  undo?: CardUndo
}

/** Most cards one reply draws; HQ sends at most this many, and the page does not trust that. */
export const MAX_CARDS_PER_REPLY = 3
const MAX_ROWS = 24
const MAX_OPTIONS = 8
const ID = /^[a-z][a-z_]{0,31}$/
export const HTTP_CONFLICT = 409

/** The ids of `meta.settings_cards`: short lowercase names only, no repeats, at most three. */
export function toSettingsCards(raw: unknown): string[] | undefined {
  if (!Array.isArray(raw)) return undefined
  const ids = [...new Set(raw.filter((r): r is string => typeof r === 'string' && ID.test(r)))].slice(0, MAX_CARDS_PER_REPLY)
  return ids.length > 0 ? ids : undefined
}

export const cardPath = (id: string) => `/api/settings/cards/${encodeURIComponent(id)}`

/** A JSON value as the page keeps it: a boolean, a whole number or a string; anything else is no value. */
function plain(v: unknown): CardValue {
  if (typeof v === 'boolean' || typeof v === 'string') return v
  if (typeof v === 'number' && Number.isFinite(v)) return Math.trunc(v)
  return null
}

const asObject = (v: unknown): Record<string, unknown> | null => (v && typeof v === 'object' && !Array.isArray(v) ? (v as Record<string, unknown>) : null)
const text = (v: unknown): string | undefined => (typeof v === 'string' && v.trim() !== '' ? v : undefined)

function toControl(raw: unknown): CardControl | null {
  const o = asObject(raw)
  if (!o) return null
  if (o.type === 'switch') return { type: 'switch' }
  if (o.type === 'choice') {
    const list = Array.isArray(o.options) ? o.options.slice(0, MAX_OPTIONS) : []
    const options = list.flatMap((c): CardChoice[] => {
      const co = asObject(c)
      const value = co && text(co.value)
      return co && value ? [{ value, label: text(co.label) ?? value }] : []
    })
    return options.length > 0 ? { type: 'choice', options } : null
  }
  if (o.type === 'stepper') {
    const min = typeof o.min === 'number' ? Math.trunc(o.min) : 0
    const max = typeof o.max === 'number' ? Math.trunc(o.max) : min
    const step = typeof o.step === 'number' ? Math.max(1, Math.trunc(o.step)) : 1
    return max < min ? null : { type: 'stepper', min, max, step, unit: typeof o.unit === 'string' ? o.unit : '' }
  }
  return null
}

function toRow(raw: unknown): CardRow | null {
  const o = asObject(raw)
  const key = o && text(o.key)
  const label = o && text(o.label)
  const control = o && toControl(o.control)
  if (!o || !key || !label || !control) return null
  return { key, label, detail: text(o.detail), control, value: plain(o.value) }
}

export function toCard(raw: unknown): SettingsCard | null {
  const o = asObject(raw)
  if (!o || typeof o.id !== 'string' || !ID.test(o.id) || !Array.isArray(o.rows)) return null
  const rows = o.rows.slice(0, MAX_ROWS).flatMap((r) => toRow(r) ?? [])
  // A card with nothing to set can still have something to say: the spending card with no limit set is a note and a link.
  const note = text(o.note)
  if (rows.length === 0 && !note) return null
  return { id: o.id, title: text(o.title) ?? o.id, rows, note, more: typeof o.more === 'string' ? o.more : '' }
}

export function toApplied(raw: unknown): CardApplied | null {
  const o = asObject(raw)
  const card = o && toCard(o.card)
  if (!o || !card) return null
  const u = asObject(o.undo)
  const key = u && text(u.key)
  return { card, summary: text(o.summary) ?? card.title, undo: u && key ? { key, value: plain(u.value), expect: plain(u.expect) } : undefined }
}

/** A tap's request. `expect` is what the card believed the row held; a row that has moved on refuses the change. */
export function changeBody(key: string, value: CardValue, expect: CardValue) {
  return expect === null ? { key, value } : { key, value, expect }
}

/** The value one tap on Less or More moves a stepper to; it stops at the ends instead of going past them. */
export function stepped(c: { min: number; max: number; step: number }, now: number, up: boolean): number {
  return Math.min(c.max, Math.max(c.min, up ? now + c.step : now - c.step))
}

export const canStep = (c: { min: number; max: number; step: number }, now: number, up: boolean) => stepped(c, now, up) !== now

/** A card with more than one row stays open after a change, so a few can be set one after the other; a single row collapses to its line. */
export const staysOpen = (card: SettingsCard) => card.rows.length > 1

/** The web page for each name in a card's `more` link. The phone has a page of its own for more of them. */
const MORE_PAGES = new Map<string, SettingsPath>([
  ['keys', '/settings/keys'],
  ['memory', '/settings/memory'],
  ['notifications', '/settings/browser'],
  ['spending', '/settings/spending'],
  ['topics', '/settings/chat'],
])

/** Where a card's `more` link goes on the web: the page that has it, else Settings. Only `hq://settings/` links are followed. */
export function moreTarget(link: string): SettingsPath | '/settings' | null {
  const m = /^hq:\/\/settings\/([a-z_]+)$/.exec(link)
  return m ? (MORE_PAGES.get(m[1]) ?? '/settings') : null
}

export async function readCard(id: string): Promise<SettingsCard | null> {
  try {
    return toCard(await hqJson<unknown>(cardPath(id)))
  } catch {
    return null
  }
}

export type ChangeResult = { kind: 'applied'; applied: CardApplied } | { kind: 'moved'; card: SettingsCard | null } | { kind: 'failed' }

/** Sends one change. A 409 means the row moved on: the card comes back as it reads now. */
export async function sendChange(id: string, key: string, value: CardValue, expect: CardValue): Promise<ChangeResult> {
  try {
    const applied = toApplied(await hqJson<unknown>(cardPath(id), 'POST', changeBody(key, value, expect)))
    return applied ? { kind: 'applied', applied } : { kind: 'failed' }
  } catch (e) {
    if (e instanceof HqHttpError && e.status === HTTP_CONFLICT) return { kind: 'moved', card: await readCard(id) }
    return { kind: 'failed' }
  }
}
