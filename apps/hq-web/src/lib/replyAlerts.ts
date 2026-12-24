// The page's half of "HQ replied". The server decides when a reply is worth an alert (it hears
// from every device whether the chat is on screen, folds a burst into one notice, and ignores
// helper turns) and sends a `reply_notice` frame; this shows it while the page is still running
// (a background tab). A closed or suspended app gets the same notice through Web Push
// (lib/webPush.ts, docs/WEB_PUSH.md), under the same tag, so one browser shows one.

import { t } from '../strings'
import { chatsShown } from './chatsShown'
import { parseRef } from './topicRef'

const PREF_KEY = 'hq.chat.replyAlerts'
const SOUND_URL = '/notification.wav'
const ICON_URL = '/icons/hq-icon-192.png'

export function alertsSupported() {
  return typeof window !== 'undefined' && 'Notification' in window
}

export function alertsEnabled() {
  if (!alertsSupported() || Notification.permission !== 'granted') return false
  try {
    return localStorage.getItem(PREF_KEY) === '1'
  } catch {
    return false
  }
}

/** Whether a person is looking at a chat right now: the main one, or a topic's. */
export function chatOnScreen(overlayOpen: boolean) {
  return chatsShown(overlayOpen) !== null
}

/** The alert for `count` replies HQ gave while nobody looked. Fixed words: the reply's text is
 * content and never leaves the page. The tags match the server's push, so a push and this page's
 * own notice replace each other. A reply in a topic's own chat (`topic`, as the frame names it) opens the topic. */
export function replyAlert(count = 1, needs = false, topic?: unknown): { title: string; options: NotificationOptions } {
  const ref = parseRef(topic)
  const base = t(needs ? 'notice_reply_needs_title' : 'notice_answered_title')
  return {
    title: count > 1 ? t('notice_reply_count', { title: base, n: count }) : base,
    options: {
      body: t(needs ? 'notice_reply_needs_body' : 'notice_answered_body'),
      icon: ICON_URL,
      tag: needs ? 'hq-chat-needs' : 'hq-chat-reply',
      data: { url: ref ? `/topics/${encodeURIComponent(ref.id)}` : '/chat', kind: needs ? 'needs' : 'updates', at: Date.now() },
    },
  }
}

/** Sound plus a system notification that opens the chat. Android only allows the service-worker kind. */
export async function alertReplyNotice(count = 1, needs = false, topic?: unknown) {
  if (!alertsEnabled()) return
  const { title, options } = replyAlert(count, needs, topic)
  new Audio(SOUND_URL).play().catch(() => {})
  try {
    const reg = await navigator.serviceWorker?.getRegistration()
    if (reg) await reg.showNotification(title, options)
    else new Notification(title, options)
  } catch (err) {
    console.warn('replyAlerts: could not show a notification', err)
  }
}
