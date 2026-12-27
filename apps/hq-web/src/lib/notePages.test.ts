import { expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { NotePages } from '~/components/notes/NotePages'
import { canvasSourceAsWords, hasPages, notePageUrl, suiteKindOf, withoutCanvasSource } from './suiteApi'
import { snippetWords } from './snippetWords'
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

test('a canvas shows its boards at once, with no button to ask for them', () => {
  const html = renderToStaticMarkup(createElement(QueryClientProvider, { client: new QueryClient() }, createElement(NotePages, { path: 'a.md', kind: 'canvas' })))
  expect(html).not.toContain(t('pages_see'))
  expect(html).toContain(t('pages_loading'))
})

const CANVAS_NOTE = '---\nsuite_kind: canvas\n---\n\nNotes above.\n\n```canvas\n<canvas>\n<board name="Home"><text>Prices</text><stat label="Today" value="18,000"/></board>\n</canvas>\n```\n\nNotes below.\n'

test('canvas markup is left out of what is read, and the words on it stand in for it in a preview', () => {
  const read = withoutCanvasSource(CANVAS_NOTE)
  expect(read).not.toContain('<board')
  expect(read).toContain('Notes above.')
  expect(read).toContain('Notes below.')
  const words = canvasSourceAsWords(CANVAS_NOTE)
  expect(words).not.toContain('<')
  for (const w of ['Home', 'Prices', 'Today 18,000']) expect(words).toContain(w)
  expect(withoutCanvasSource('```js\nconst a = 1\n```\n')).toBe('```js\nconst a = 1\n```\n')
})

test('a search match inside canvas markup reads as words', () => {
  expect(snippetWords('<board name="Home" size="phone"><text>Matooke prices</text><stat label="Today" val')).toBe('Home · Matooke prices · Today')
  expect(snippetWords('a < b in the ledger')).toBe('a < b in the ledger')
})
