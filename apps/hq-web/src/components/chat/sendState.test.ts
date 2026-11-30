import { describe, expect, test } from 'bun:test'
import { sendState } from './ChatComposer'

const base = { connected: true, running: false, canQueue: true, plain: true, blocked: false, hasContent: true }

describe('sendState', () => {
  test('an idle chat sends at once and queues nothing', () => {
    expect(sendState(base)).toEqual({ queueing: false, canSend: true })
  })
  test('plain text sent while a reply runs waits for it', () => {
    expect(sendState({ ...base, running: true })).toEqual({ queueing: true, canSend: true })
  })
  test('files cannot wait behind a reply, so Send stays off', () => {
    expect(sendState({ ...base, running: true, plain: false })).toEqual({ queueing: false, canSend: false })
  })
  test('a shared computer has no outbox, so a running reply still blocks Send', () => {
    expect(sendState({ ...base, running: true, canQueue: false }).canSend).toBe(false)
  })
  test('nothing typed, or a file still uploading, never sends', () => {
    expect(sendState({ ...base, hasContent: false }).canSend).toBe(false)
    expect(sendState({ ...base, blocked: true }).canSend).toBe(false)
  })
  test('with HQ out of reach plain text waits in the outbox', () => {
    expect(sendState({ ...base, connected: false })).toEqual({ queueing: true, canSend: true })
    expect(sendState({ ...base, connected: false, canQueue: false }).canSend).toBe(false)
  })
})
