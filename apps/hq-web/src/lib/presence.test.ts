import { afterEach, beforeEach, expect, test } from 'bun:test'
import { HEARTBEAT_MS, presenceFrame, startPresence } from './presence'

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
  const stop = startPresence((f) => (sent.push(f as { looking: boolean }), true), () => looking, () => clock)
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
  const stop = startPresence((f) => (open ? (sent.push(f), true) : false), () => true, () => 0)
  expect(sent).toHaveLength(0)
  open = true
  listeners['visibilitychange']()
  expect(sent).toHaveLength(1)
  stop()
})

test('the frame names the device, never the chat', () => {
  expect(presenceFrame(true, 'web-x')).toEqual({ type: 'presence', client: 'web-x', looking: true })
})
