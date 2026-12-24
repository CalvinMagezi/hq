import { expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { NotePages } from '~/components/notes/NotePages'
import { hasPages, notePageUrl, suiteKindOf } from './suiteApi'
import { t } from '~/strings'

test('the pages view is offered for decks, documents and sheets only', () => {
  const note = (kind: string) => `---\ntitle: X\nsuite_kind: ${kind}\n---\n\n# X\n`
  expect(suiteKindOf(note('slides'))).toBe('slides')
  expect(suiteKindOf('---\ntitle: X\nsuite_kind: "doc"\n---\n')).toBe('doc')
  expect(suiteKindOf('# no front matter\nsuite_kind: doc')).toBeNull()
  expect(suiteKindOf('---\ntitle: X\n---\n\nsuite_kind: doc\n')).toBeNull()
  for (const k of ['doc', 'slides', 'sheet', 'dashboard', 'canvas']) expect(hasPages(k)).toBe(true)
  for (const k of [null, 'drive-item', 'other']) expect(hasPages(k)).toBe(false)
})

test('a page address carries the note path encoded', () => {
  expect(notePageUrl('Notebooks/Office/My deck.md', 2)).toBe('/api/suite/page?path=Notebooks%2FOffice%2FMy%20deck.md&n=2')
})

test('the pages start closed, so a note opens as fast as before', () => {
  const html = renderToStaticMarkup(createElement(QueryClientProvider, { client: new QueryClient() }, createElement(NotePages, { path: 'a.md' })))
  expect(html).toContain(t('pages_see'))
  expect(html).toContain('aria-expanded="false"')
  expect(html).not.toContain('<img')
})
