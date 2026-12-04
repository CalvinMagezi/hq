import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import type { ThreadMessage } from '~/store/threadStore'
import { FoldBar, MoveBar, PickRow } from './FoldPicker'
import { NOT_PICKING, type Picking } from './usePicking'

const render = (el: Parameters<typeof renderToStaticMarkup>[0]) => renderToStaticMarkup(el)
const noop = () => undefined
const picking = (ids: string[]): Picking => ({ active: true, ids: new Set(ids), start: noop, toggle: noop, cancel: noop })
const msg = (messageId: string) => ({ messageId, role: 'user', content: 'x', createdAt: 0 }) as ThreadMessage

describe('a message while picking', () => {
  test('outside picking it is drawn exactly as it was, with nothing around it', () => {
    expect(render(createElement(PickRow, { id: 'a', picking: NOT_PICKING }, createElement('p', null, 'hello')))).toBe('<p>hello</p>')
  })
  test('the row is one checkbox with its state, and what is inside it cannot be tapped', () => {
    const out = render(createElement(PickRow, { id: 'a', picking: picking(['a']) }, createElement('p', null, 'hello')))
    expect(out).toContain('role="checkbox"')
    expect(out).toContain('aria-checked="true"')
    expect(out).toContain('inert')
    expect(render(createElement(PickRow, { id: 'a', picking: picking([]) }, createElement('p', null, 'hello')))).toContain('aria-checked="false"')
  })
  test('one that cannot be picked is dimmed and has no checkbox', () => {
    const out = render(createElement(PickRow, { id: 'a', picking: picking([]), pickable: false }, createElement('p', null, 'hello')))
    expect(out).not.toContain('role="checkbox"')
    expect(out).toContain('is-off')
  })
})

describe('the fold sheet', () => {
  const messages = [msg('a'), msg('b'), msg('c')]
  test('says how many are picked and starts with Fold off until there is a name', () => {
    const out = render(createElement(FoldBar, { picking: picking(['a', 'c']), messages, onDone: noop }))
    expect(out).toContain('Fold 2 messages')
    expect(out).toContain('Tap messages to add or remove. Others stay where they are.')
    expect(out).toContain('Add to a topic')
    expect(out).toMatch(/<button[^>]*disabled=""[^>]*>Fold<\/button>/)
  })
  test('with nothing picked it does not claim a count', () => {
    expect(render(createElement(FoldBar, { picking: picking([]), messages, onDone: noop }))).toContain('Fold messages')
  })
})

describe('the move bar', () => {
  test('offers a topic or out of every topic, off until something is picked', () => {
    const out = render(createElement(MoveBar, { topicId: 't1', picking: picking([]), messages: [msg('a')], onDone: noop }))
    expect(out).toContain('To a topic')
    expect(out).toContain('Out of every topic')
    expect(out.match(/disabled=""/g)).toHaveLength(2)
    const some = render(createElement(MoveBar, { topicId: 't1', picking: picking(['a']), messages: [msg('a')], onDone: noop }))
    expect(some).toContain('Move 1 message')
    expect(some).not.toContain('disabled=""')
  })
})
