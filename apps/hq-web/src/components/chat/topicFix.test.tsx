import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { parseTopic } from '~/lib/topicsApi'
import { TopicFixSheet } from './TopicFixSheet'

const noop = () => undefined
const topic = (keptOpen: boolean) =>
  parseTopic({ id: 't1', tag: 'portfolio', name: 'Portfolio', state: 'open', kept_open: keptOpen, message_count: 8, folded: false, needs_owner: false, running: false, created_at: '', last_activity_at: '' })!
const render = (keptOpen = false) => renderToStaticMarkup(createElement(TopicFixSheet, { topic: topic(keptOpen), onClose: noop, onChanged: noop, onMovePick: noop, onGone: noop }))

describe('Fix this topic', () => {
  test('lists the five fixes with the words on the board', () => {
    const out = render()
    for (const line of ['Fix this topic', 'HQ will sometimes file things wrong.', 'Rename', 'The #tag keeps working', 'Merge into another topic', 'Move messages out', 'Pick them', 'Keep open', 'Never folds or settles', 'Remove the topic', 'Messages stay in the chat'])
      expect(out).toContain(line)
  })
  test('Keep open is a switch that shows its state', () => {
    expect(render(false)).toContain('role="switch" aria-checked="false"')
    expect(render(true)).toContain('role="switch" aria-checked="true"')
  })
})
