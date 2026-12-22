import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { WalkAwayButton, WalkAwayStrip, type WalkAway } from './WalkAway'
import { MORNING_HOUR, leftWords, minutesLeft, minutesUntil } from '~/lib/walkAwayApi'
import { t } from '~/strings'

const walk = (over: Partial<WalkAway> = {}): WalkAway => ({
  status: { active: false, max_minutes: 1440, floor: [] },
  left: 0,
  busy: false,
  failed: false,
  clearFailed: () => {},
  start: async () => true,
  extend: () => {},
  stop: () => {},
  ...over,
})
const on = walk({ status: { active: true, ends_at: 2_000_000_000, max_minutes: 1440, floor: [] }, left: 130 })
const strip = (w: WalkAway) => renderToStaticMarkup(createElement(WalkAwayStrip, { walk: w }))
const button = (w: WalkAway) => renderToStaticMarkup(createElement(WalkAwayButton, { walk: w, onClick: () => {} }))

describe('walk-away on the web', () => {
  test('until 7 AM is the next one, and one a few minutes off means tomorrow', () => {
    expect(minutesUntil(MORNING_HOUR, new Date(2026, 0, 10, 22, 0))).toBe(9 * 60)
    expect(minutesUntil(MORNING_HOUR, new Date(2026, 0, 10, 5, 30))).toBe(90)
    expect(minutesUntil(MORNING_HOUR, new Date(2026, 0, 10, 6, 57))).toBe(24 * 60 + 3)
  })

  test('time left rounds up and never goes below zero', () => {
    expect(minutesLeft(120, 1_000)).toBe(2)
    expect(minutesLeft(120, 500_000)).toBe(0)
    expect(leftWords(130)).toBe(t('walk_away_left_hm', { h: 2, m: 10 }))
    expect(leftWords(45)).toBe(t('walk_away_left_m', { m: 45 }))
    expect(leftWords(0)).toBe(t('walk_away_left_m', { m: 1 }))
  })

  test('the strip shows only while walking away, with the time left and both ways to change it', () => {
    expect(strip(walk())).toBe('')
    const out = strip(on)
    expect(out).toContain(t('walk_away_on_label', { left: leftWords(130) }))
    expect(out).toContain(t('walk_away_plus'))
    expect(out).toContain(t('walk_away_stop'))
  })

  test('the clock says whether it is on, and waits for HQ before it shows', () => {
    expect(button(walk({ status: null }))).toBe('')
    expect(button(walk())).toContain('aria-pressed="false"')
    expect(button(on)).toContain('aria-pressed="true"')
  })
})
