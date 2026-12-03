import { describe, expect, test } from 'bun:test'
import { extractHtmlDocument, frameDocument, HTML_FRAME_POLICY, htmlSaveFileName, isHtmlPath } from './htmlDashboard'

describe('htmlDashboard', () => {
  test('isHtmlPath matches .html and .htm paths', () => {
    expect(isHtmlPath('Exports/2026-11/dash.html')).toBe(true)
    expect(isHtmlPath('Notebooks/Report.HTM')).toBe(true)
    expect(isHtmlPath('Notebooks/Plan.md')).toBe(false)
    expect(isHtmlPath(null)).toBe(false)
  })

  test('extractHtmlDocument detects standalone HTML in a markdown note (with or without frontmatter)', () => {
    const doc = '<!DOCTYPE html><html><body><h1>Sales</h1></body></html>'
    expect(extractHtmlDocument(doc, 'Notebooks/Sales.md')).toBe(doc)

    const withFm = `---\ntitle: Sales Dashboard\n---\n\n<html lang="en"><body><script>console.log(1)</script></body></html>`
    expect(extractHtmlDocument(withFm, 'Notebooks/Sales.md')).toBe(
      '<html lang="en"><body><script>console.log(1)</script></body></html>',
    )
  })

  test('extractHtmlDocument accepts any non-empty .html file and rejects ordinary markdown', () => {
    expect(extractHtmlDocument('<div>Widget</div>', 'Exports/dash.html')).toBe('<div>Widget</div>')
    expect(extractHtmlDocument('# Heading\n\n| A | B |\n|---|---|\n| 1 | 2 |', 'Notebooks/Sheet.md')).toBeNull()
    expect(extractHtmlDocument('Here is an example:\n\n```html\n<html></html>\n```', 'Notebooks/Guide.md')).toBeNull()
  })

  test('htmlSaveFileName produces a .html file name', () => {
    expect(htmlSaveFileName('Exports/2026-11/dash.html')).toBe('dash.html')
    expect(htmlSaveFileName('Notebooks/Sales Dashboard.md')).toBe('Sales Dashboard.html')
    expect(htmlSaveFileName(null)).toBe('dashboard.html')
  })

  describe('a dashboard saved as a fenced html block', () => {
    const page = '<!doctype html>\n<html><body><h1>Matooke prices</h1><table><tr><td>Kampala</td><td>12,000</td></tr></table></body></html>'
    const note = (body: string) => `---\ntitle: Matooke\n---\n${body}`

    test('a heading and one fenced html document renders as a page', () => {
      expect(extractHtmlDocument(note(`# Matooke prices\n\n\`\`\`html\n${page}\n\`\`\`\n`), 'Exports/Matooke.md')).toBe(page)
    })

    test('accepts a longer fence, tildes, an uppercase tag and CRLF line ends', () => {
      expect(extractHtmlDocument(`# T\n\n\`\`\`\`HTML\n${page}\n\`\`\`\`\n`, 'a.md')).toBe(page)
      expect(extractHtmlDocument(`~~~html\n${page}\n~~~`, 'a.md')).toBe(page)
      expect(extractHtmlDocument(`# T\r\n\`\`\`html\r\n${page.replace(/\n/g, '\r\n')}\r\n\`\`\``, 'a.md')).toBe(page)
    })

    test('keeps a nested ``` that is shorter than the fence inside the page', () => {
      const inner = `${page}\n<pre>\`\`\`</pre>`
      expect(extractHtmlDocument(`\`\`\`\`html\n${inner}\n\`\`\`\``, 'a.md')).toBe(inner)
    })

    test('a guide that quotes html, or has other code or much prose, stays a note', () => {
      expect(extractHtmlDocument(`Example:\n\n\`\`\`html\n<html></html>\n\`\`\``, 'a.md')).toBeNull()
      expect(extractHtmlDocument(`\`\`\`html\n${page}\n\`\`\`\n\n\`\`\`bash\nls\n\`\`\``, 'a.md')).toBeNull()
      expect(extractHtmlDocument(`\`\`\`js\nconsole.log(1)\n\`\`\`\n\n\`\`\`html\n${page}\n\`\`\``, 'a.md')).toBeNull()
      expect(extractHtmlDocument(`${'Some long explanation. '.repeat(30)}\n\n\`\`\`html\n${page}\n\`\`\``, 'a.md')).toBeNull()
    })

    test('a fence that never closes, a fragment, or another language is not a page', () => {
      expect(extractHtmlDocument(`# T\n\`\`\`html\n${page}`, 'a.md')).toBeNull()
      expect(extractHtmlDocument(`# T\n\`\`\`html\n${'<div>fragment only</div>'.repeat(5)}\n\`\`\``, 'a.md')).toBeNull()
      expect(extractHtmlDocument(`# T\n\`\`\`xml\n${page}\n\`\`\``, 'a.md')).toBeNull()
    })
  })

  describe('frameDocument', () => {
    test('puts the no-network policy first, after the doctype and inside head', () => {
      const out = frameDocument('<!DOCTYPE html><html><head><title>x</title></head><body><script src="https://cdn.example.com/c.js"></script></body></html>')
      expect(out.startsWith('<!DOCTYPE html>')).toBe(true)
      expect(out.indexOf('Content-Security-Policy')).toBeLessThan(out.indexOf('<title>'))
      expect(out.indexOf('Content-Security-Policy')).toBeLessThan(out.indexOf('cdn.example.com'))
      expect(out).toContain(HTML_FRAME_POLICY)
    })

    test('works without head, without html, and for a bare fragment', () => {
      expect(frameDocument('<!doctype html><html lang="en"><body>a</body></html>')).toMatch(/<html lang="en"><meta http-equiv/)
      expect(frameDocument('<!doctype html><body>a</body>')).toMatch(/^<!doctype html><meta http-equiv/)
      expect(frameDocument('<div>a</div>')).toMatch(/^<meta http-equiv=.*<div>a<\/div>$/)
      expect(frameDocument('<header>h</header>')).toMatch(/^<meta http-equiv/)
    })

    test('the policy allows no network: nothing but none, inline and data', () => {
      expect(HTML_FRAME_POLICY).toContain("default-src 'none'")
      expect(HTML_FRAME_POLICY).not.toMatch(/https?:|\*|connect-src|frame-src|'self'/)
    })
  })
})
