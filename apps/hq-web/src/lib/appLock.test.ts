import { describe, expect, test } from 'bun:test'
import { awayTooLong, readUnlockAnswer, refusalLine, toStatus, validPin } from './appLock'
import { noteLocked, setLockedHandler, setUnlockToken, unlockFrame, unlockToken, onUnlockChange } from './unlockToken'

describe('validPin', () => {
  test('four to eight digits, nothing else', () => {
    expect(validPin('2580')).toBe(true)
    expect(validPin('12345678')).toBe(true)
    expect(validPin('123')).toBe(false)
    expect(validPin('123456789')).toBe(false)
    expect(validPin('12a4')).toBe(false)
    expect(validPin(' 2580')).toBe(false)
  })
})

describe('toStatus', () => {
  test('a missing field reads as off and the server default for minutes away', () => {
    expect(toStatus({})).toEqual({ set: false, waitSecs: 0, unlocked: false, awayMinutes: 5 })
    expect(toStatus({ set: true, wait_secs: 30, unlocked: false, away_minutes: 3 })).toEqual({ set: true, waitSecs: 30, unlocked: false, awayMinutes: 3 })
  })
})

describe('readUnlockAnswer', () => {
  test('403 is a wrong PIN, 429 a wait, anything else unreachable', () => {
    expect(readUnlockAnswer(403, { tries_left: 3, wait_secs: 0 })).toEqual({ kind: 'wrong', triesLeft: 3, waitSecs: 0 })
    expect(readUnlockAnswer(429, { wait_secs: 60 })).toEqual({ kind: 'wait', waitSecs: 60 })
    expect(readUnlockAnswer(502, {})).toEqual({ kind: 'unreachable' })
  })
})

describe('refusalLine', () => {
  test('says how many tries are left, then how long to wait', () => {
    expect(refusalLine({ kind: 'wrong', triesLeft: 1, waitSecs: 0 })).toBe('Wrong PIN. 1 try left before a wait.')
    expect(refusalLine({ kind: 'wrong', triesLeft: 3, waitSecs: 0 })).toBe('Wrong PIN. 3 tries left before a wait.')
    expect(refusalLine({ kind: 'wrong', triesLeft: 0, waitSecs: 30 })).toBe('Too many wrong PINs. Try again in 30 s.')
    expect(refusalLine({ kind: 'wait', waitSecs: 60 })).toBe('Too many wrong PINs. Try again in 60 s.')
  })
})

describe('awayTooLong', () => {
  test('asks again only after the minutes away have passed', () => {
    const hidden = 1_000_000
    expect(awayTooLong(null, hidden + 60 * 60_000, 5)).toBe(false)
    expect(awayTooLong(hidden, hidden + 4 * 60_000, 5)).toBe(false)
    expect(awayTooLong(hidden, hidden + 5 * 60_000, 5)).toBe(true)
  })
})

describe('unlockToken', () => {
  test('is held in memory and tells listeners when it changes', () => {
    let calls = 0
    const stop = onUnlockChange(() => calls++)
    setUnlockToken('abc')
    setUnlockToken('abc')
    expect(unlockToken()).toBe('abc')
    setUnlockToken(null)
    expect(calls).toBe(2)
    stop()
  })
})

describe('the chat socket and a 423', () => {
  test('the unlock frame carries the token, and no token locks the socket', () => {
    setUnlockToken('t1')
    expect(unlockFrame()).toEqual({ type: 'unlock', token: 't1' })
    setUnlockToken(null)
    expect(unlockFrame()).toEqual({ type: 'unlock' })
  })

  test('a 423 reaches the lock', () => {
    let calls = 0
    setLockedHandler(() => calls++)
    noteLocked()
    expect(calls).toBe(1)
    setLockedHandler(null)
    noteLocked()
    expect(calls).toBe(1)
  })
})
