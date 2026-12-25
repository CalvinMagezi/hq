import { describe, expect, test } from 'bun:test'
import { renderToStaticMarkup } from 'react-dom/server'
import { Linked } from './Linked'

const html = (text: string) => renderToStaticMarkup(<Linked text={text} />)
const hrefs = (text: string) => [...html(text).matchAll(/href="([^"]*)"/g)].map((m) => m[1])

describe('addresses in my own messages', () => {
  test('become links, and the words around them stay as typed', () => {
    const out = html('see https://example.com/a?x=1, then (http://example.org).')
    expect(out).toContain('>https://example.com/a?x=1</a>, then (<a')
    expect(out).toContain('>http://example.org</a>).')
  })

  test('a bracket the address opened stays in it', () => {
    expect(hrefs('https://example.com/wiki/Cow_(animal)')).toEqual(['https://example.com/wiki/Cow_(animal)'])
  })

  test('other schemes and a bare prefix are left as words', () => {
    expect(hrefs('javascript:alert(1) file:///etc/passwd https:// ok')).toEqual([])
  })
})
