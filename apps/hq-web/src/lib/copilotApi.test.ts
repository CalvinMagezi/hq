import { expect, test } from 'bun:test'
import { hostLooksRight, isWaiting, remaining, type CopilotState } from './copilotApi'

const base: CopilotState = { phase: 'idle', connected: false, source: 'none', host: null }

test('the page keeps asking only while GitHub is being waited on', () => {
  expect(isWaiting({ ...base, phase: 'code' })).toBe(true)
  expect(isWaiting({ ...base, phase: 'checking' })).toBe(true)
  for (const phase of ['idle', 'done', 'failed'] as const) expect(isWaiting({ ...base, phase })).toBe(false)
  expect(isWaiting(null)).toBe(false)
})

test('a company address is a name.ghe.com, and empty or github.com is the usual one', () => {
  for (const ok of ['', ' ', 'github.com', 'https://acme.ghe.com/', 'Acme.GHE.com', 'a-b.ghe.com']) expect(hostLooksRight(ok)).toBe(true)
  for (const bad of ['acme.com', 'ghe.com', 'a.b.ghe.com', 'acme.ghe.com.evil.io', '-a.ghe.com', 'acme ghe.com']) expect(hostLooksRight(bad)).toBe(false)
})

test('the code life reads in minutes while it is long and seconds when it is short', () => {
  expect(remaining(900)).toEqual({ unit: 'm', n: 15 })
  expect(remaining(89)).toEqual({ unit: 's', n: 89 })
  expect(remaining(undefined)).toEqual({ unit: 's', n: 0 })
})
