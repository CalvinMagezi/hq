import { describe, expect, test } from 'bun:test'
import { unsandboxedMinutesLeft } from './sessionsApi'

describe('unsandboxedMinutesLeft', () => {
  const at = (expires_at: number) => ({ level: 'off' as const, since: 0, expires_at })
  test('rounds up so a running approval never reads as zero', () => {
    expect(unsandboxedMinutesLeft(at(1000 + 61), 1000 * 1000)).toBe(2)
    expect(unsandboxedMinutesLeft(at(1000 + 1), 1000 * 1000)).toBe(1)
    expect(unsandboxedMinutesLeft(at(1000 - 30), 1000 * 1000)).toBe(1)
  })
  test('counts whole hours as minutes for the caller to split', () => {
    expect(unsandboxedMinutesLeft(at(1000 + 3 * 3600), 1000 * 1000)).toBe(180)
  })
})
