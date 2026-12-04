import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { REF } from '~/lib/topicsFixtures'
import { FromChips } from './FromChips'
import { TopicsUiContext } from './TopicsContext'

const render = (enabled: boolean, topics: (typeof REF)[keyof typeof REF][], opened: string[] = []) =>
  renderToStaticMarkup(
    createElement(TopicsUiContext.Provider, { value: { enabled, openTopic: (t, o) => opened.push(`${t.tag}:${o?.focus ? 'focus' : 'view'}`) } }, createElement(FromChips, { topics })),
  )

describe('From chips', () => {
  test('one source: the chip and Continue there', () => {
    const out = render(true, [REF.website])
    expect(out).toContain('From Personal website')
    expect(out).toContain('Continue there')
    expect(out).toContain('aria-label="From Personal website. Opens that topic at the source."')
  })
  test('several sources: a chip each, and no Continue there', () => {
    const out = render(true, [REF.website, REF.factories])
    expect(out).toContain('From Software factories')
    expect(out).not.toContain('Continue there')
  })
  test('topics off: nothing is drawn, so an old reply never shows a dead chip', () => {
    expect(render(false, [REF.website])).toBe('')
  })
})
