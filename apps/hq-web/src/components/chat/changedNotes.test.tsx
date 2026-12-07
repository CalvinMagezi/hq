import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { ChangedNotes } from './ChangedNotes'
import { toThreadMessage } from '~/lib/threadApi'
import { toChangedNotes, undoLine, undone } from '~/lib/turnUndo'
import { tn } from '~/strings'

const draw = (count: number) =>
  renderToStaticMarkup(
    createElement(QueryClientProvider, { client: new QueryClient() }, createElement(ChangedNotes, { changed: { count, paths: [], turn: 'm-1' } })),
  )

describe('ChangedNotes', () => {
  test('says how many notes HQ changed, singular and plural', () => {
    expect(draw(1)).toContain(tn('chat_changed_notes', 1))
    expect(draw(3)).toContain(tn('chat_changed_notes', 3))
  })

  test('offers no Undo until the server says there is something to take back', () => {
    // The first paint has no answer yet, so no button that could do nothing.
    expect(draw(2)).not.toContain('<button')
  })
})

describe('toChangedNotes', () => {
  test('keeps a well-formed value', () => {
    expect(toChangedNotes({ count: 2, paths: ['Notebooks/a.md', 4], turn: ' m-9 ' })).toEqual({ count: 2, paths: ['Notebooks/a.md'], turn: 'm-9' })
  })

  test('drops anything without a count or a turn', () => {
    expect(toChangedNotes(undefined)).toBeUndefined()
    expect(toChangedNotes('3')).toBeUndefined()
    expect(toChangedNotes({ count: 0, turn: 'm' })).toBeUndefined()
    expect(toChangedNotes({ count: 1.5, turn: 'm' })).toBeUndefined()
    expect(toChangedNotes({ count: 2, paths: [] })).toBeUndefined()
  })

  test('rides on a saved reply', () => {
    const m = toThreadMessage({
      message_id: 'r-1',
      thread_id: 't',
      role: 'assistant',
      content: 'Done.',
      created_at: '2026-12-07T10:00:00Z',
      meta: { changed_notes: { count: 1, paths: ['Notebooks/a.md'], turn: 'm-1' } },
    })
    expect(m.changedNotes?.turn).toBe('m-1')
  })
})

describe('undoLine', () => {
  test('says all, some or nothing from what the server answered', () => {
    expect(undoLine({ put_back: 2, removed: 1, left: 0 })).toBe('all')
    expect(undoLine({ put_back: 1, removed: 0, left: 2 })).toBe('some')
    expect(undoLine({ put_back: 0, removed: 0, left: 3 })).toBe('none')
    expect(undone({ put_back: 2, removed: 1, left: 0 })).toBe(3)
  })
})
