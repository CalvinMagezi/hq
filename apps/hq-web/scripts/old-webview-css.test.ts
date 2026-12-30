import { describe, expect, test } from 'bun:test'
import postcss from 'postcss'
import { oldWebViewCss } from './old-webview-css'

const run = (css: string) => postcss([oldWebViewCss()]).process(css, { from: undefined }).css.replace(/\s+/g, ' ')

describe('old WebView CSS', () => {
  test('an app container query is repeated as a media query for browsers without container queries', () => {
    const out = run('@container app (min-width:768px){.a-rail{display:flex}}')
    expect(out).toStartWith('@container app (min-width:768px){.a-rail{display:flex}}')
    expect(out.replace(/\s/g, '')).toContain('@supportsnot(container-type:inline-size){@media(min-width:768px){.a-rail{display:flex}}}')
  })

  test('the copy keeps both bounds, the nested media query and a width it can read', () => {
    const out = run('@container app (min-width:1100px) and (max-width:1399px){@media (hover:hover){.a{width:min(400px,38cqi)}}}')
    expect(out).toContain('@media (min-width:1100px) and (max-width:1399px)')
    expect(out).toContain('38vw')
    expect(out).toContain('38cqi')
  })

  test('other containers are left alone', () => {
    const css = '@container (max-width: 400px){.a{display:none}}'
    expect(run(css)).toBe(css)
  })

  test('a dynamic height gets a plain one first', () => {
    expect(run('.a{height:100dvh}').replace(/\s/g, '')).toBe('.a{height:100vh;height:100dvh}')
  })
})
