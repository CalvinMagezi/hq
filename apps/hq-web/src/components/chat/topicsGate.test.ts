import { describe, expect, test } from 'bun:test'
import { parseConfig } from '~/lib/topicsApi'
import { config } from '~/lib/topicsFixtures'
import { topicsOn } from './useTopicsChat'

describe('when topics show', () => {
  test('an old server (no config route) and an owner who switched them off both leave the flat chat', () => {
    expect(topicsOn(null, true)).toBe(false)
    expect(topicsOn(parseConfig(config(false)), true)).toBe(false)
  })
  test('on, in the main chat, they show', () => {
    expect(topicsOn(parseConfig(config(true)), true)).toBe(true)
  })
  test('an earlier chat never shows topics, even when they are on', () => {
    expect(topicsOn(parseConfig(config(true)), false)).toBe(false)
  })
})
