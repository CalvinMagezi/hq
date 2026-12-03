import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { NowLine } from './NowStrip'
import { toNow, type NowSuggestion } from '~/lib/nowApi'
import { t } from '~/strings'

const due: NowSuggestion = { key: 'due:t1', kind: 'now_due', label: 'Due today: Pay rent', prompt: 'Help me pay rent', why: 'A task of yours is due today' }
const matter: NowSuggestion = { key: 'matter:m:ab12', kind: 'now_matter', label: 'Pick up: call Sarah', prompt: 'Pick this up', why: 'Left open in a chat' }

const draw = (items: NowSuggestion[]) => renderToStaticMarkup(createElement(NowLine, { items, onPick: () => {}, onAnswer: () => {} }))

describe('NowLine', () => {
  test('draws nothing when nothing is pending', () => {
    expect(draw([])).toBe('')
  })

  test('shows each suggestion with a way to dismiss it', () => {
    const out = draw([due])
    expect(out).toContain('Due today: Pay rent')
    expect(out).toContain(t('chat_now_dismiss'))
  })

  test('only an open matter can be marked done; a due task is finished in Tasks', () => {
    expect(draw([due])).not.toContain(t('chat_now_done'))
    expect(draw([matter])).toContain(t('chat_now_done'))
  })
})

describe('toNow', () => {
  test('keeps well-formed suggestions and at most two', () => {
    const body = { suggestions: [due, matter, { ...due, key: 'due:t9' }] }
    expect(toNow(body).map((s) => s.key)).toEqual(['due:t1', 'matter:m:ab12'])
  })

  test('drops anything malformed and survives a bad body', () => {
    expect(toNow({ suggestions: [{ key: 'x' }, null, 5, { ...due, label: '' }] })).toEqual([])
    expect(toNow(null)).toEqual([])
    expect(toNow({ suggestions: 'no' })).toEqual([])
    expect(toNow(undefined)).toEqual([])
  })
})
