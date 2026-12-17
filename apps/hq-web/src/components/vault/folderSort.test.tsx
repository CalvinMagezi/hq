import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { RouterProvider, createMemoryHistory, createRootRoute, createRouter } from '@tanstack/react-router'
import { acceptFolderSort, sortFolderNotes } from './noteRows'
import { FolderView } from './NoteViews'

const note = (name: string) => ({ name, path: `Notebooks/Work/${name}` })
const A = note('Alpha.md')
const B = note('Beta.md')
const C = note('Gamma.md')
const D = note('Delta.md')
const TIMES = {
  [A.path]: '2026-12-01T10:00:00Z',
  [B.path]: '2026-12-16T10:00:00Z',
  [C.path]: '2026-12-10T10:00:00Z',
}

describe('sorting the notes of a folder', () => {
  test('by name is A to Z whatever the order they arrived in', () => {
    expect(sortFolderNotes([C, A, B], 'name').map((n) => n.name)).toEqual(['Alpha.md', 'Beta.md', 'Gamma.md'])
  })
  test('newest first puts the latest change on top', () => {
    expect(sortFolderNotes([A, B, C], 'newest', TIMES).map((n) => n.name)).toEqual(['Beta.md', 'Gamma.md', 'Alpha.md'])
  })
  test('a note whose time is not known goes last, in name order, and a bad time counts as unknown', () => {
    const times = { ...TIMES, [D.path]: 'not a date' }
    expect(sortFolderNotes([D, A, B], 'newest', times).map((n) => n.name)).toEqual(['Beta.md', 'Alpha.md', 'Delta.md'])
    expect(sortFolderNotes([D, C], 'newest', {}).map((n) => n.name)).toEqual(['Delta.md', 'Gamma.md'])
  })
  test('the list that came in is left as it was', () => {
    const input = [C, A, B]
    sortFolderNotes(input, 'name')
    expect(input.map((n) => n.name)).toEqual(['Gamma.md', 'Alpha.md', 'Beta.md'])
  })
  test('only the two orders are accepted from storage', () => {
    expect(acceptFolderSort('name')).toBe(true)
    expect(acceptFolderSort('newest')).toBe(true)
    expect(acceptFolderSort('size')).toBe(false)
  })
})

describe('the folder page', () => {
  async function page(entries: { name: string; path: string; isDir: boolean }[], mtimes?: Record<string, string>) {
    const router = createRouter({
      routeTree: createRootRoute({ component: () => createElement(FolderView, { dirPath: 'Notebooks/Work', entries, mtimes, onNewHere: () => {} }) }),
      history: createMemoryHistory({ initialEntries: ['/'] }),
    })
    await router.load()
    return renderToStaticMarkup(createElement(RouterProvider, { router }))
  }
  const entries = [A, B].map((n) => ({ ...n, isDir: false }))
  test('offers the two orders as radio buttons once there is more than one note', async () => {
    const html = await page(entries, TIMES)
    expect(html).toContain('role="radiogroup"')
    expect(html).toMatch(/aria-checked="true"[^>]*>A to Z</)
    expect(html).toMatch(/aria-checked="false"[^>]*>Newest first</)
  })
  test('shows no order choice for a single note', async () => {
    expect(await page([{ ...A, isDir: false }], TIMES)).not.toContain('role="radiogroup"')
  })
  test('each note shows when it changed, and one with no time shows nothing', async () => {
    const html = await page(entries, { [A.path]: new Date(Date.now() - 3 * 3600_000).toISOString() })
    expect(html).toContain('3 h ago')
    expect(html.match(/ago/g)?.length).toBe(1)
  })
})
