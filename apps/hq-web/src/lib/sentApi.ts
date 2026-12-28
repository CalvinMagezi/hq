// Text waiting to be copied on another device (`/api/sent`, `crates/hq-web/src/sent_api.rs`).

import { hqJson } from './hqAuth'

export interface SentText {
  id: string
  /** Who sent it, as HQ knows them. */
  from: string
  /** Epoch seconds. */
  at: number
  until: number
  secret: boolean
  text: string
}

export interface SentResponse {
  items: SentText[]
  /** The Lockbox is shut, so nothing can be sent. */
  shut: boolean
  /** HQ is using a screen, so the words are held back until it is done. */
  hidden: boolean
}

export const SENT_KEY = ['sent-text'] as const

export const fetchSent = (): Promise<SentResponse> => hqJson('/api/sent')
export const sendText = (text: string, secret: boolean): Promise<{ id: string }> => hqJson('/api/sent', 'POST', { text, secret })
export const removeSent = (id: string): Promise<unknown> => hqJson(`/api/sent/${encodeURIComponent(id)}`, 'DELETE')
export const removeAllSent = (): Promise<unknown> => hqJson('/api/sent', 'DELETE')

/** The HQ phone app's own clipboard, which can keep a password out of the keyboard's history. */
interface PhoneClipboard {
  copy(text: string, secret: boolean): boolean
}

/**
 * Puts `text` on this device's clipboard. Called straight from a press with no await before it, which
 * some browsers require. False where the browser cannot, such as a page over plain http.
 */
export function copyOnThisDevice(text: string, secret: boolean): Promise<boolean> {
  const phone = (globalThis as { HQClipboard?: PhoneClipboard }).HQClipboard
  if (phone) return Promise.resolve(phone.copy(text, secret))
  const clipboard = globalThis.navigator?.clipboard
  if (!clipboard) return Promise.resolve(false)
  return clipboard.writeText(text).then(
    () => true,
    () => false,
  )
}
