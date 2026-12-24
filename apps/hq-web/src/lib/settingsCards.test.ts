import { describe, expect, test } from 'bun:test'
import { toThreadMessage } from './threadApi'
import { cardPath, changeBody, canStep, moreTarget, staysOpen, stepped, toApplied, toCard, toSettingsCards } from './settingsCards'

const card = {
  id: 'topics',
  title: 'Topics',
  note: 'Timings',
  more: 'hq://settings/topics',
  rows: [
    { key: 'topics.enabled', label: 'Topics', control: { type: 'switch' }, value: true },
    { key: 'topics.route', label: 'Routing', control: { type: 'choice', options: [{ value: 'off', label: 'Off' }, { value: 'shadow' }] }, value: 'off' },
    { key: 'topics.fold_after_minutes', label: 'Fold after', control: { type: 'stepper', min: 15, max: 60, step: 15, unit: 'min' }, value: 30 },
    { key: 'bad', label: 'No control', control: { type: 'dial' }, value: 1 },
  ],
}

describe('settings cards', () => {
  test('a reply names at most three well-formed ids, no repeats', () => {
    expect(toSettingsCards(['model', 'model', 'Bad Id', 7, 'memory', 'topics', 'notifications'])).toEqual(['model', 'memory', 'topics'])
    expect(toSettingsCards('model')).toBeUndefined()
    expect(toSettingsCards([])).toBeUndefined()
    const m = toThreadMessage({ message_id: 'a', thread_id: 't', role: 'assistant', content: 'Here.', created_at: '2026-12-05T10:00:00Z', meta: { settings_cards: ['model'] } })
    expect(m.settingsCards).toEqual(['model'])
  })

  test('a card keeps the rows it can draw and drops the rest', () => {
    const c = toCard(card)
    expect(c?.rows.map((r) => r.key)).toEqual(['topics.enabled', 'topics.route', 'topics.fold_after_minutes'])
    expect(c?.rows[1].control).toEqual({ type: 'choice', options: [{ value: 'off', label: 'Off' }, { value: 'shadow', label: 'shadow' }] })
    expect(toCard({ ...card, id: 'Not An Id' })).toBeNull()
    expect(toCard({ ...card, rows: [], note: undefined })).toBeNull()
    expect(toCard(null)).toBeNull()
  })

  test('a card with no rows but a note is still a card: no spending limit is set', () => {
    const c = toCard({ id: 'spending', title: 'Spending limits', rows: [], note: 'No limit is set.', more: 'hq://settings/spending' })
    expect(c?.rows).toEqual([])
    expect(c?.note).toBe('No limit is set.')
  })

  test('an applied answer carries the card, the line and the undo', () => {
    const a = toApplied({ card, summary: 'Routing: shadow', undo: { key: 'topics.route', value: 'off', expect: 'shadow' } })
    expect(a?.summary).toBe('Routing: shadow')
    expect(a?.undo).toEqual({ key: 'topics.route', value: 'off', expect: 'shadow' })
    expect(toApplied({ card, summary: 'Done' })?.undo).toBeUndefined()
    expect(toApplied({ summary: 'x' })).toBeNull()
  })

  test('a change says what the row held, so a row that moved on is refused', () => {
    expect(changeBody('a', true, false)).toEqual({ key: 'a', value: true, expect: false })
    expect(changeBody('a', true, null)).toEqual({ key: 'a', value: true })
    expect(cardPath('model')).toBe('/api/settings/cards/model')
  })

  test('a stepper stops at its ends', () => {
    const s = { min: 15, max: 60, step: 15 }
    expect(stepped(s, 30, true)).toBe(45)
    expect(stepped(s, 60, true)).toBe(60)
    expect(stepped(s, 15, false)).toBe(15)
    expect(canStep(s, 60, true)).toBe(false)
    expect(canStep(s, 30, false)).toBe(true)
  })

  test('only Settings links are followed, and a single row collapses', () => {
    expect(moreTarget('hq://settings/keys')).toBe('/settings/keys')
    expect(moreTarget('hq://settings/topics')).toBe('/settings/chat')
    expect(moreTarget('hq://settings/notifications')).toBe('/settings/browser')
    expect(moreTarget('hq://settings/calendar')).toBe('/settings')
    expect(moreTarget('hq://settings/constructor')).toBe('/settings')
    expect(moreTarget('https://example.com')).toBeNull()
    expect(moreTarget('hq://chat')).toBeNull()
    const c = toCard(card)!
    expect(staysOpen(c)).toBe(true)
    expect(staysOpen({ ...c, rows: [c.rows[0]] })).toBe(false)
  })
})
