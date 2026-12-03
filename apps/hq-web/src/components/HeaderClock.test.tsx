import { describe, expect, test } from 'bun:test'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { HeaderClock } from './HeaderClock'

const css = readFileSync(join(import.meta.dir, '..', 'styles', 'aligned-ui.css'), 'utf8')

describe('the header clock', () => {
  test('draws nothing on the server, so the prerendered page and the first client render agree', () => {
    expect(renderToStaticMarkup(createElement(HeaderClock))).toBe('')
  })
  test('is hidden on a phone, the time alone from 768 px, and the day and city from 1024 px', () => {
    expect(css).toMatch(/\.a-clock\{display:none;/)
    expect(css).toMatch(/@container app \(min-width:768px\)\{[^@]*\.a-clock\{display:flex\}/)
    expect(css).toMatch(/\.a-clock-day\{display:none;/)
    expect(css).toMatch(/@container app \(min-width:1024px\)\{[^@]*\.a-clock-day\{display:block\}/)
  })
})
