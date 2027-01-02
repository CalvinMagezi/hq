// The Android app can show another device's HQ whole: a tablet mirroring the phone. It fills the screen
// with no bar of its own, so the way back to the tablet's own HQ is in this page's Settings. The app
// marks the tab (`WebHost.MIRROR_SCRIPT`) and takes the navigation to `LEAVE_MIRROR_PATH` itself.
import { useEffect, useState } from 'react'
import { addToDraft } from '~/components/chat/draftStore'
import { hqIdReady } from '~/lib/savedCopy'
import { t } from '~/strings'

export const MIRROR_KEY = 'hq-mirror'
/** Where the app leaves words typed in its capture sheet, for the chat box (`WebHost.wordsScript`). */
export const MIRROR_WORDS_KEY = 'hq-mirror-words'
export const LEAVE_MIRROR_PATH = '/__hq/own'
/** Set by an app that can hold a talk with the HQ it mirrors; an older one does not, and no button is drawn. */
export const MIRROR_TALK_KEY = 'hq-mirror-talk'
export const TALK_PATH = '/__hq/talk'

export function isMirrored(): boolean {
  try {
    return window.sessionStorage.getItem(MIRROR_KEY) === '1'
  } catch {
    return false
  }
}

/** Where the app leaves how this device reaches that HQ (`WebHost.linkScript`), and the event it then fires. */
export const MIRROR_LINK_KEY = 'hq-mirror-link'

export interface MirrorLink {
  path: 'direct' | 'relay' | 'none'
  rtt_ms: number | null
  heard_secs: number | null
}

/** The connection in one sentence, so a slow screen can be told from a slow HQ. */
export function mirrorLinkLine(link: MirrorLink): string {
  if (link.path !== 'none' && link.rtt_ms !== null) {
    return t(link.path === 'direct' ? 'mirror_link_direct' : 'mirror_link_relay', { ms: link.rtt_ms })
  }
  const minutes = Math.floor((link.heard_secs ?? 0) / 60)
  return minutes > 0 ? t('mirror_link_heard', { minutes }) : t('mirror_link_none')
}

function readLink(): MirrorLink | null {
  try {
    const raw = window.sessionStorage.getItem(MIRROR_LINK_KEY)
    const link = raw ? (JSON.parse(raw) as MirrorLink) : null
    return link && ['direct', 'relay', 'none'].includes(link.path) ? link : null
  } catch {
    return null
  }
}

/** The app's newest word on the connection; `null` off a mirrored page, and on an app that does not say. */
export function useMirrorLink(): MirrorLink | null {
  const [link, setLink] = useState<MirrorLink | null>(null)
  useEffect(() => {
    if (!isMirrored()) return
    const read = () => setLink(readLink())
    read()
    window.addEventListener(MIRROR_LINK_KEY, read)
    return () => window.removeEventListener(MIRROR_LINK_KEY, read)
  }, [])
  return link
}

/** True once the page knows it is mirrored; false on the first render, so hydration matches. */
export function useMirrored(): boolean {
  const [mirrored, setMirrored] = useState(false)
  useEffect(() => setMirrored(isMirrored()), [])
  return mirrored
}

/** Tells the app this page offers the way back, so its Back button can behave as on the phone. */
export function useOfferLeaveMirror(): void {
  useEffect(() => {
    if (isMirrored()) document.documentElement.setAttribute('data-mirror', '1')
  }, [])
}

/** True on a mirrored page whose app can hold the talk. False on the first render, so hydration matches. */
export function useMirrorTalk(): boolean {
  const [can, setCan] = useState(false)
  useEffect(() => {
    try {
      setCan(isMirrored() && window.sessionStorage.getItem(MIRROR_TALK_KEY) === '1')
    } catch {
      setCan(false)
    }
  }, [])
  return can
}

/** Asks the app for a talk; this device hears and speaks, and the HQ on the screen answers. */
export function askForTalk(): void {
  window.location.assign(TALK_PATH)
}

export function leaveMirror(): void {
  window.location.assign(LEAVE_MIRROR_PATH)
}

/** The words the app left, once. The page is marked, so the app knows they were taken. */
export function takeMirrorWords(): string | null {
  if (!isMirrored()) return null
  try {
    const words = window.sessionStorage.getItem(MIRROR_WORDS_KEY)
    if (!words) return null
    window.sessionStorage.removeItem(MIRROR_WORDS_KEY)
    document.documentElement.setAttribute('data-mirror-words', '1')
    return words
  } catch {
    return null
  }
}

/** Puts those words in the main chat's box once HQ has said which chat that is, after any saved draft is back. */
export function useMirrorWords(mainThreadId: string | undefined): void {
  useEffect(() => {
    if (!mainThreadId) return
    void hqIdReady().then(() => {
      const words = takeMirrorWords()
      if (words) addToDraft(mainThreadId, words)
    })
  }, [mainThreadId])
}
