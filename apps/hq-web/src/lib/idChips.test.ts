import { describe, expect, test } from 'bun:test'
import { chipIdsInHtml, shortId, splitIds } from './idChips'

const SES = 'hs-claude-1a2b3c4d5e'
const UUID = '0b6f3c1e-7a42-4d0e-9c1b-2f8e5d6a7b90'

describe('id chips', () => {
  test('a session id becomes the tool and the last four characters', () => {
    expect(shortId(SES)).toEqual({ short: 'claude …4d5e', full: SES })
  })
  test('a task uuid becomes its tail', () => {
    expect(shortId(UUID).short).toBe('…7b90')
  })
  test('plain text is cut around its ids', () => {
    const parts = splitIds(`Sent to ${SES} and ${UUID}.`)
    expect(parts.map((p) => ('text' in p ? p.text : p.id.full))).toEqual(['Sent to ', SES, ' and ', UUID, '.'])
  })
  test('words that only look a little like ids stay words', () => {
    expect(splitIds('the hs-t5 pane and abc-def')).toEqual([{ text: 'the hs-t5 pane and abc-def' }])
  })
  test('html text gets chips; code, links and attributes do not', () => {
    const html = `<p>Sent to ${SES}</p><pre><code>ssh ${SES}</code></pre><a href="/h/${SES}">${SES}</a><p>again ${SES}</p>`
    const out = chipIdsInHtml(html, (id) => `Show ${id}`)
    expect(out.match(/data-id-chip/g)).toHaveLength(2)
    expect(out).toContain(`<pre><code>ssh ${SES}</code></pre>`)
    expect(out).toContain(`<a href="/h/${SES}">${SES}</a>`)
  })
  test('html with no id is returned as it came', () => {
    const html = '<p>Hello <b>there</b></p>'
    expect(chipIdsInHtml(html, () => '')).toBe(html)
  })
})
