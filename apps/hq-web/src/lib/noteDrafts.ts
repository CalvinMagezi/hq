// What was typed into a note and not saved yet, one entry per note. It is written down while typing, so a tab the
// phone's browser drops loses nothing. It belongs to one HQ and goes with the browser's wipe. On a shared computer it
// lasts as long as the tab, like the sign-in.

import { useSyncExternalStore } from 'react'
import { currentHqId, hqIdReady, keyFor } from './savedCopy'
import { isSharedComputer } from './sharedComputer'
import { onBeforeReload } from './version'

export const NOTE_DRAFTS_KEY = 'hq-note-drafts'
/** The oldest go first past this many notes. */
export const MAX_NOTE_DRAFTS = 20
const WRITE_MS = 400
/** The quick note that has no file yet: its title, then its text from the second line on. */
export const NEW_NOTE = ':new'

export interface NoteDraft {
  text: string
  /** The note's version the text was typed over: a save against a newer one asks instead of overwriting. */
  base?: string
  at: number
}

type Drafts = Record<string, NoteDraft>

let drafts: Drafts = {}
/** Notes changed here and not written down yet. Another tab's notes are never touched. */
const unwritten = new Set<string>()
let timer: ReturnType<typeof setTimeout> | null = null
const listeners = new Set<() => void>()

function place(): { store: Storage; key: string } | null {
  try {
    const id = currentHqId()
    if (!id) return null
    return { store: isSharedComputer() ? sessionStorage : localStorage, key: keyFor(NOTE_DRAFTS_KEY, id) }
  } catch {
    return null
  }
}

function readSaved(): Drafts {
  try {
    const at = place()
    return at ? (JSON.parse(at.store.getItem(at.key) ?? '{}') as Drafts) : {}
  } catch {
    return {}
  }
}

/** Writes what is waiting now. Called when typing pauses and when the page is hidden or closed. */
export function flushNoteDrafts() {
  if (timer) clearTimeout(timer)
  timer = null
  const at = place()
  if (!at || unwritten.size === 0) return
  const all = readSaved()
  for (const path of unwritten) {
    if (drafts[path]) all[path] = drafts[path]
    else delete all[path]
  }
  const newest = Object.entries(all).sort((a, b) => b[1].at - a[1].at).slice(0, MAX_NOTE_DRAFTS)
  try {
    if (newest.length === 0) at.store.removeItem(at.key)
    else at.store.setItem(at.key, JSON.stringify(Object.fromEntries(newest)))
    unwritten.clear()
  } catch {
    // Blocked or full storage: the text still lives in this page.
  }
}

function changed(path: string, next: NoteDraft | null) {
  const { [path]: _, ...rest } = drafts
  drafts = next ? { ...rest, [path]: next } : rest
  unwritten.add(path)
  for (const l of listeners) l()
}

export function keepNoteDraft(path: string, text: string, base?: string) {
  changed(path, { text, base, at: Date.now() })
  timer ??= setTimeout(flushNoteDrafts, WRITE_MS)
}

/** The note was saved, or the person chose not to keep the text. */
export function dropNoteDraft(path: string) {
  if (!drafts[path]) return
  changed(path, null)
  flushNoteDrafts()
}

export function noteDraft(path: string): NoteDraft | null {
  return drafts[path] ?? null
}

/** Reads what an earlier page left behind. What was typed here since wins. */
export function loadNoteDrafts() {
  drafts = { ...readSaved(), ...drafts }
  flushNoteDrafts()
  for (const l of listeners) l()
}

/** Part of the browser's wipe: nothing waiting may be written after it. */
export function clearNoteDrafts() {
  if (timer) clearTimeout(timer)
  timer = null
  unwritten.clear()
  drafts = {}
  try {
    const at = place()
    at?.store.removeItem(at.key)
  } catch {
    // Blocked storage holds nothing.
  }
  for (const l of listeners) l()
}

export function useNoteDraft(path: string): NoteDraft | null {
  return useSyncExternalStore(
    (cb) => {
      listeners.add(cb)
      return () => void listeners.delete(cb)
    },
    () => noteDraft(path),
    () => null,
  )
}

if (typeof window !== 'undefined') {
  onBeforeReload(flushNoteDrafts)
  // A phone's browser drops a hidden page without another word.
  window.addEventListener('pagehide', flushNoteDrafts)
  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'hidden') flushNoteDrafts()
  })
  void hqIdReady().then(loadNoteDrafts)
}
