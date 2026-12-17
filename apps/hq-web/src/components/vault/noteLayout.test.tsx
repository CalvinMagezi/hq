import { describe, expect, test } from 'bun:test'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { RouterProvider, createMemoryHistory, createRootRoute, createRouter } from '@tanstack/react-router'
import { panesClass } from '~/components/ui/Panes'
import { acceptNoteWidth, DEFAULT_NOTE_WIDTH, NOTE_WIDTHS, noteWidthCss } from '~/lib/noteWidth'
import { CopyPathMenu } from '~/components/CopyPathMenu'
import { NoteLayout } from './NoteViews'

async function inRouter(view: ReturnType<typeof createElement>): Promise<string> {
  const router = createRouter({ routeTree: createRootRoute({ component: () => view }), history: createMemoryHistory({ initialEntries: ['/'] }) })
  await router.load()
  return renderToStaticMarkup(createElement(RouterProvider, { router }))
}

describe('the page width of a note', () => {
  test('four choices, Standard by default, and only those are accepted from storage', () => {
    expect(NOTE_WIDTHS).toEqual(['narrow', 'standard', 'wide', 'full'])
    expect(DEFAULT_NOTE_WIDTH).toBe('standard')
    expect(acceptNoteWidth('wide')).toBe(true)
    expect(acceptNoteWidth('huge')).toBe(false)
    expect(acceptNoteWidth(720)).toBe(false)
  })
  test('Standard keeps the 720 px column the notes have always had, and Full lifts the limit', () => {
    expect(noteWidthCss('standard')).toBe('720px')
    expect(noteWidthCss('full')).toBe('none')
  })
  test('the More menu offers the four as radio buttons, with the one in use checked', () => {
    // The menu draws only once opened, from a position; render it open at a fixed place.
    ;(globalThis as { window?: unknown }).window = { innerWidth: 1600, innerHeight: 900, addEventListener: () => {}, removeEventListener: () => {} }
    const html = renderToStaticMarkup(
      createElement(CopyPathMenu, { menu: { relPath: 'Notebooks/a.md', x: 10, y: 10 }, onClose: () => {}, width: { value: 'wide', onChange: () => {} } }),
    )
    delete (globalThis as { window?: unknown }).window
    expect(html).toContain('role="radiogroup"')
    expect(html.match(/role="radio"/g)?.length).toBe(4)
    expect(html).toMatch(/aria-checked="true"[^>]*>Wide</)
    expect(html).toMatch(/aria-checked="false"[^>]*>Narrow</)
  })
})

describe('the About panel beside a note', () => {
  test('a docked panel that is folded away puts side-hidden on the panes', () => {
    expect(panesClass({ side: 'x', sideHidden: true } as never)).toContain('side-hidden')
    expect(panesClass({ side: 'x' } as never)).not.toContain('side-hidden')
  })
  const layout = (over: Record<string, unknown>) =>
    inRouter(createElement(NoteLayout, { filePath: 'Notebooks/a.md', side: createElement('b', null, 'about'), sideOpen: false, onToggleSide: () => {}, onMore: () => {}, children: 'text', ...over } as never))
  test('where it docks, the button says Hide details, and Show details once folded', async () => {
    expect(await layout({ docked: true, sideHidden: false })).toContain('aria-label="Hide details"')
    const hidden = await layout({ docked: true, sideHidden: true })
    expect(hidden).toContain('aria-label="Show details"')
    expect(hidden).toContain('side-hidden')
  })
  test('where it is a sheet, the button keeps its old name and follows the sheet', async () => {
    const html = await layout({ docked: false, sideOpen: true })
    expect(html).toContain('aria-label="About this note"')
    expect(html).toContain('aria-expanded="true"')
  })
})
