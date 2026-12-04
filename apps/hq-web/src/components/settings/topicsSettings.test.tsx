import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { minutesWords } from '~/lib/topicWords'
import { ChatSettings } from './ChatSettings'
import { TopicsSettingsRows } from './TopicsSettings'

const storage = { getItem: () => null, setItem: () => undefined }
;(globalThis as { window?: unknown }).window ??= { matchMedia: () => ({ matches: false }), localStorage: storage }
;(globalThis as { localStorage?: unknown }).localStorage ??= storage

const rows = (enabled: boolean, over: object = {}) =>
  renderToStaticMarkup(createElement(TopicsSettingsRows, { config: { contract: 1, enabled, foldAfterMinutes: 60, settleAfterDays: 7 }, busy: false, failed: false, onSwitch: () => undefined, ...over }))

describe('the topics settings', () => {
  test('a switch that shows its state, and the two times as read-only values', () => {
    expect(rows(true)).toMatch(/aria-checked="true"[^>]*aria-labelledby="st-topics-label"/)
    expect(rows(false)).toMatch(/aria-checked="false"[^>]*aria-labelledby="st-topics-label"/)
    const out = rows(true)
    expect(out).toContain('Group the chat into topics')
    expect(out).toContain('Fold after')
    expect(out).toContain('1 hour')
    expect(out).toContain('Settle after')
    expect(out).toContain('7 days')
    expect(out).toContain('Every fold can be undone')
    expect(out.match(/role="switch"/g)).toHaveLength(1)
  })
  test('while it changes the switch is busy, and a failure is said out loud', () => {
    expect(rows(true, { busy: true })).toContain('aria-busy="true"')
    expect(rows(true, { failed: true })).toContain("Couldn&#x27;t change this. Try again.")
  })
  test('an old server, or no connection, leaves the Chat page as it was', () => {
    const out = renderToStaticMarkup(createElement(QueryClientProvider, { client: new QueryClient() }, createElement(ChatSettings)))
    expect(out).not.toContain('Group the chat into topics')
  })
  test('times in words', () => {
    expect(minutesWords(60)).toBe('1 hour')
    expect(minutesWords(45)).toBe('45 minutes')
    expect(minutesWords(120)).toBe('2 hours')
    expect(minutesWords(1440)).toBe('1 day')
  })
})
