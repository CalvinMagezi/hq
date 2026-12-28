import { afterEach, beforeEach, expect, test } from 'bun:test'
import { chatsShown, showTopicChat } from './chatsShown'
import { atHand, HEARTBEAT_MS, IDLE_MS, presenceFrame, startPresence, watchForUse } from './presence'

const listeners: Record<string, () => void> = {}
const realDoc = (globalThis as { document?: unknown }).document

beforeEach(() => {
  ;(globalThis as { document?: unknown }).document = {
    addEventListener: (type: string, fn: () => void) => { listeners[type] = fn },
    removeEventListener: (type: string) => { delete listeners[type] },
  }
})
afterEach(() => {
  ;(globalThis as { document?: unknown }).document = realDoc
})

test('a device that looks says so at once, repeats each heartbeat, and says when it stops', () => {
  const sent: Array<{ looking: boolean }> = []
  let looking = false
  let clock = 0
  const stop = startPresence((f) => (sent.push(f as { looking: boolean }), true), () => (looking ? ['main'] : null), () => clock)
  expect(sent).toHaveLength(0)
  looking = true
  listeners['visibilitychange']()
  expect(sent.map((s) => s.looking)).toEqual([true])
  clock += 5_000
  listeners['visibilitychange']()
  expect(sent).toHaveLength(1)
  clock += HEARTBEAT_MS
  listeners['visibilitychange']()
  expect(sent).toHaveLength(2)
  looking = false
  listeners['visibilitychange']()
  expect(sent.map((s) => s.looking)).toEqual([true, true, false])
  stop()
  expect(sent).toHaveLength(3)
})

test('a frame the socket could not take is tried again', () => {
  let open = false
  const sent: unknown[] = []
  const stop = startPresence((f) => (open ? (sent.push(f), true) : false), () => ['main'], () => 0)
  expect(sent).toHaveLength(0)
  open = true
  listeners['visibilitychange']()
  expect(sent).toHaveLength(1)
  stop()
})

test('opening a topic says so at once, and closing it too', () => {
  const sent: unknown[] = []
  ;(globalThis as { document?: unknown }).document = { ...(globalThis as { document?: object }).document, visibilityState: 'visible' }
  ;(globalThis as { window?: unknown }).window = { location: { pathname: '/topics' } }
  const stop = startPresence((f) => (sent.push(f), true), () => chatsShown(false), () => 0)
  expect(sent).toHaveLength(0)
  const close = showTopicChat('th-1')
  expect(sent.at(-1)).toMatchObject({ looking: true, chats: ['th-1'] })
  close()
  expect(sent.at(-1)).toMatchObject({ looking: false })
  // A topic nobody has written in has no chat yet: a chat is on screen, and it is not the main one.
  const early = showTopicChat(undefined)
  expect(sent.at(-1)).toMatchObject({ looking: true, chats: [] })
  early()
  // Beside the main chat on a wide screen, both are in front of the owner.
  ;(globalThis as { window?: unknown }).window = { location: { pathname: '/chat' } }
  const beside = showTopicChat('th-1')
  expect(sent.at(-1)).toMatchObject({ chats: ['main', 'th-1'] })
  beside()
  stop()
  delete (globalThis as { window?: unknown }).window
})

test('the frame names the device and what is on screen', () => {
  expect(presenceFrame(['main'], 'web-x')).toEqual({ type: 'presence', client: 'web-x', looking: true, chats: ['main'] })
  expect(presenceFrame(null, 'web-x')).toEqual({ type: 'presence', client: 'web-x', looking: false })
})

test('a page left alone or behind another window is not the owner watching', () => {
  const uses: Record<string, () => void> = {}
  let focused = true
  ;(globalThis as { document?: unknown }).document = {
    addEventListener: () => {},
    removeEventListener: () => {},
    hasFocus: () => focused,
  }
  ;(globalThis as { window?: unknown }).window = {
    addEventListener: (type: string, fn: () => void) => { uses[type] = fn },
    removeEventListener: (type: string) => { delete uses[type] },
  }
  let clock = 1_000
  const stop = watchForUse(() => clock)
  expect(atHand(clock)).toBe(true)
  clock += IDLE_MS
  expect(atHand(clock)).toBe(false)
  uses['keydown']()
  expect(atHand(clock)).toBe(true)
  focused = false
  expect(atHand(clock)).toBe(false)
  stop()
  expect(Object.keys(uses)).toHaveLength(0)
  delete (globalThis as { window?: unknown }).window
})
