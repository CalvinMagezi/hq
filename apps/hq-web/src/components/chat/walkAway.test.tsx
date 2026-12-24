import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { WalkAwayStrip, type WalkAway } from './WalkAway'
import { leftWords, minutesLeft } from '~/lib/walkAwayApi'
import { t } from '~/strings'

const walk = (over: Partial<WalkAway> = {}): WalkAway => ({
  status: { active: false },
  left: 0,
  busy: false,
  failed: false,
  extend: () => {},
  stop: () => {},
  ...over,
})
const strip = (w: WalkAway) => renderToStaticMarkup(createElement(WalkAwayStrip, { walk: w }))

describe('a walk-away an older phone app started', () => {
  test('time left rounds up and never goes below zero', () => {
    expect(minutesLeft(120, 1_000)).toBe(2)
    expect(minutesLeft(120, 500_000)).toBe(0)
    expect(leftWords(130)).toBe(t('walk_away_left_hm', { h: 2, m: 10 }))
    expect(leftWords(45)).toBe(t('walk_away_left_m', { m: 45 }))
    expect(leftWords(0)).toBe(t('walk_away_left_m', { m: 1 }))
  })

  test('the strip shows only while walking away, with the time left and both ways to change it', () => {
    expect(strip(walk())).toBe('')
    const out = strip(walk({ status: { active: true, ends_at: 2_000_000_000 }, left: 130 }))
    expect(out).toContain(t('walk_away_on_label', { left: leftWords(130) }))
    expect(out).toContain(t('walk_away_plus'))
    expect(out).toContain(t('walk_away_stop'))
  })
})
