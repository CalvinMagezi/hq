import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { HtmlDashboardView } from './HtmlDashboardView'

describe('HtmlDashboardView', () => {
  test('renders a sandboxed iframe with allow-scripts and without allow-same-origin, plus full screen and save actions', () => {
    const html = renderToStaticMarkup(
      createElement(HtmlDashboardView, {
        html: '<!DOCTYPE html><html><body><h1>Sales</h1></body></html>',
        path: 'Exports/2026-11/dash.html',
        title: 'Sales Dashboard',
      }),
    )
    expect(html).toContain('<iframe')
    expect(html).toContain('sandbox="allow-scripts"')
    expect(html).not.toContain('allow-same-origin')
    expect(html).toContain('srcDoc=')
    expect(html).toContain('Open full screen')
    expect(html).toContain('Save as file')
  })

  test('the frame document carries the no-outside-network policy', () => {
    const html = renderToStaticMarkup(
      createElement(HtmlDashboardView, { html: '<!DOCTYPE html><html><body><img src="https://x.example.com/a.png"></body></html>' }),
    )
    expect(html).toContain('Content-Security-Policy')
    expect(html).toContain('default-src &#x27;none&#x27;')
  })
})
