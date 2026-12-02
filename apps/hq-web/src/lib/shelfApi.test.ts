import { describe, expect, test } from 'bun:test'
import { isWebUrl, linkHost, shelfQuery, toShelfItem } from './shelfApi'

describe('shelfQuery', () => {
  test('each tab asks for its own slice', () => {
    expect(shelfQuery('made')).toBe('kind=files&by=hq')
    expect(shelfQuery('saved')).toBe('kind=saved')
    expect(shelfQuery('shared')).toBe('kind=files&by=you')
    expect(shelfQuery('links')).toBe('kind=links')
  })
})

describe('links', () => {
  test('the host names a link and a bad address is shown whole', () => {
    expect(linkHost('https://example.com/a/b?c=1')).toBe('example.com')
    expect(linkHost('not a url')).toBe('not a url')
  })
  test('only http and https are opened', () => {
    expect(isWebUrl('https://example.com')).toBe(true)
    expect(isWebUrl('http://example.com')).toBe(true)
    for (const bad of ['javascript:alert(1)', 'data:text/html,x', 'file:///etc/passwd', 'example.com', '']) {
      expect(isWebUrl(bad), bad).toBe(false)
    }
  })
})

describe('toShelfItem', () => {
  test('reads a file and a link from the server', () => {
    const file = toShelfItem({ kind: 'file', by: 'you', name: 'r.pdf', path: '_media/web/r.pdf', mime: 'application/pdf', size: 10, thread_id: 't', thread_title: 'School', message_id: 'm', created_at: '2026-12-01T10:00:00Z' })
    expect(file).toMatchObject({ kind: 'file', by: 'you', path: '_media/web/r.pdf', threadTitle: 'School' })
    const link = toShelfItem({ kind: 'link', by: 'hq', name: 'https://example.com', thread_id: 't', thread_title: '', message_id: 'm', created_at: '2026-12-01T10:00:00Z' })
    expect(link).toMatchObject({ kind: 'link', by: 'hq', path: undefined })
  })
})
