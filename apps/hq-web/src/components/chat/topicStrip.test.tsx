import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { parseTopic } from '~/lib/topicsApi'
import { TopicStrip } from './TopicStrip'

const noop = () => undefined
const row = (id: string, chat: Record<string, unknown>) => {
  const t = parseTopic({ id, tag: id, name: `Name of ${id}`, chat: { thread_id: `th-${id}`, ...chat } })
  if (!t) throw new Error('fixture')
  return t
}

describe('the topic strip', () => {
  const chats = [row('website', { running: true }), row('land', { needs_owner: true })]
  const render = (current?: { id: string; tag: string; name: string }) => renderToStaticMarkup(createElement(TopicStrip, { chats, current, onMain: noop, onOpen: noop, onAll: noop }))

  test('says running and waiting in words as well as with a shape', () => {
    const out = render()
    expect(out).toContain('aria-label="Name of website, working"')
    expect(out).toContain('aria-label="Name of land, needs you"')
    expect(out).toContain('hq-strip-dot')
    expect(out).toContain('>!</b>')
    expect(out).toContain('All topics')
  })
  test('marks where the owner is: main, or the open topic', () => {
    expect(render()).toMatch(/aria-current="page">Main</)
    const out = render({ id: 'website', tag: 'website', name: 'Name of website' })
    expect(out).not.toMatch(/aria-current="page">Main</)
    expect(out.match(/aria-current="page"/g)).toHaveLength(1)
  })
})
