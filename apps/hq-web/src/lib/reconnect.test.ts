import { describe, expect, test } from 'bun:test'
import { clearRestarting, noteHello, noteRestarting, onSocketKick, restartDeadline, returningSoon, socketDelayMs } from './reconnect'

const waits = (soon: boolean) => [0, 1, 2, 3, 4, 5].map((n) => socketDelayMs(n, soon, 0.5))

describe('socket backoff', () => {
  test('grows to 8 s while HQ starts and 15 s otherwise', () => {
    expect(waits(true)).toEqual([1000, 2000, 4000, 8000, 8000, 8000])
    expect(waits(false)).toEqual([1000, 2000, 4000, 8000, 15000, 15000])
  })

  test('is spread by a fifth', () => {
    expect(socketDelayMs(0, false, 0)).toBe(800)
    expect(socketDelayMs(0, false, 1)).toBe(1200)
  })
})

describe('restart notice', () => {
  test('counts as returning for the expected time and a little more, until the socket is back', () => {
    noteRestarting(20, 1_000)
    expect(restartDeadline()).toBe(31_000)
    expect(returningSoon(30_999)).toBe(true)
    expect(returningSoon(31_000)).toBe(false)
    noteRestarting('soon', 0)
    expect(restartDeadline()).toBe(30_000)
    clearRestarting()
    expect(returningSoon(1)).toBe(false)
  })
})

describe('hello', () => {
  test('tells the socket to try once when HQ comes back, not on every answer', () => {
    let kicks = 0
    const off = onSocketKick(() => kicks++)
    noteHello(true, false)
    expect(kicks).toBe(0)
    noteHello(false, false)
    noteHello(true, true)
    expect(returningSoon(0)).toBe(true)
    expect(kicks).toBe(0)
    noteHello(true, false)
    noteHello(true, false)
    expect(kicks).toBe(1)
    off()
  })
})
