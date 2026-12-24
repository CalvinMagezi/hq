import { describe, expect, test } from 'bun:test'
import { createElement, type ReactElement } from 'react'
import { RouterProvider, createMemoryHistory, createRootRoute, createRouter } from '@tanstack/react-router'
import { renderToStaticMarkup } from 'react-dom/server'
import type { HqRead, PinnedNote } from '~/lib/vaultApi'
import { PinsStrip } from './HomeSections'
import { PinsPageView } from './PinsPage'
import { OpenMattersRowView } from './OpenMattersRow'
import { HQ_OWN_GROUP, PINS_IN_ROW, TOP_GROUP, groupPins, pinGroupName, unlistedReads } from './pinGroups'

async function inRouter(view: ReactElement): Promise<string> {
  const router = createRouter({
    routeTree: createRootRoute({ component: () => view }),
    history: createMemoryHistory({ initialEntries: ['/'] }),
  })
  await router.load()
  return renderToStaticMarkup(createElement(RouterProvider, { router }))
}

const pin = (path: string, over: Partial<PinnedNote> = {}): PinnedNote => ({ title: path.split('/').pop() ?? path, path, preview: '', tags: [], ...over })
const noop = () => {}

describe('pin groups', () => {
  test('a pin belongs to its top project folder', () => {
    expect(pinGroupName('Notebooks/Projects/Agent-HQ/Spec.md')).toBe('Agent-HQ')
    expect(pinGroupName('Notebooks/Inbox/a/b.md')).toBe('Inbox')
    expect(pinGroupName('Notebooks/Loose.md')).toBe(TOP_GROUP)
    expect(pinGroupName('Notebooks/Projects/Loose.md')).toBe('Projects')
    expect(pinGroupName('_system/SOUL.md')).toBe(HQ_OWN_GROUP)
  })

  test('folders that differ only in case are one group; unfiled and HQ pins come last', () => {
    const groups = groupPins([
      pin('_system/SOUL.md'),
      pin('Notebooks/Loose.md'),
      pin('Notebooks/Projects/agent-hq/b.md'),
      pin('Notebooks/Projects/Agent-HQ/a.md'),
      pin('Notebooks/Inbox/c.md'),
    ])
    expect(groups.map((g) => g.name)).toEqual(['agent-hq', 'Inbox', TOP_GROUP, HQ_OWN_GROUP])
    expect(groups[0].pins.map((p) => p.path)).toEqual(['Notebooks/Projects/agent-hq/b.md', 'Notebooks/Projects/Agent-HQ/a.md'])
  })

  test('only pins the notes list lacks count as "also reads"', () => {
    const reads: HqRead[] = [
      { path: 'Notebooks/a.md', title: 'A', listed: true },
      { path: '_plans/p.md', title: 'P', listed: false },
    ]
    expect(unlistedReads(reads).map((r) => r.path)).toEqual(['_plans/p.md'])
    expect(unlistedReads(undefined)).toEqual([])
  })
})

describe('Vault home pins', () => {
  const many = Array.from({ length: 22 }, (_, i) => pin(`Notebooks/Inbox/n${i}.md`, { hqReads: i < 3 }))

  test('22 pins show as one row of four and a way to all of them', async () => {
    const html = await inRouter(createElement(PinsStrip, { notes: many }))
    expect(html.match(/an-pin an-pin-compact/g)?.length).toBe(PINS_IN_ROW)
    expect(html).toContain('All 22 pinned')
    expect(html).toContain('href="/notes/pins"')
    expect(html).toContain('HQ reads')
  })

  test('suggested pins stay out of the row and wait behind one short line', async () => {
    const notes = [pin('Notebooks/a.md', { suggestedBy: 'hs-claude-1' }), pin('Notebooks/b.md')]
    const html = await inRouter(createElement(PinsStrip, { notes }))
    expect(html.match(/an-pin an-pin-compact/g)?.length).toBe(1)
    expect(html).toContain('1 pin suggested by HQ')
    expect(html).not.toContain('Keep pin')
  })
})

describe('All pins page', () => {
  test('groups pins, marks what HQ reads, and offers Unpin on each', async () => {
    const html = await inRouter(
      createElement(PinsPageView, {
        notes: [pin('Notebooks/Projects/A/x.md', { hqReads: true }), pin('Notebooks/Projects/B/y.md')],
        hqReads: [{ path: 'Notebooks/Projects/A/x.md', title: 'x', listed: true }],
        hqReadsCap: 10,
        onUnpin: noop,
        onKeepPin: noop,
        onNotNow: noop,
      }),
    )
    expect(html).toContain('HQ reads 1 of these in every chat, at most 10.')
    expect(html.match(/Unpin/g)?.length).toBe(2)
    expect(html).toContain('aria-label="A"')
    expect(html).toContain('aria-label="B"')
    expect(html.match(/HQ reads<\/span>/g)?.length).toBe(1)
  })

  test('suggestions come first with Keep and Not now; pins HQ reads from its own folders close the page', async () => {
    const html = await inRouter(
      createElement(PinsPageView, {
        notes: [pin('Notebooks/a.md', { suggestedBy: 'hs-claude-1' })],
        hqReads: [{ path: '_plans/p.md', title: 'A plan', listed: false }],
        hqReadsCap: 10,
        onUnpin: noop,
        onKeepPin: noop,
        onNotNow: noop,
      }),
    )
    expect(html.indexOf('Suggested by HQ')).toBeLessThan(html.indexOf('HQ also reads'))
    expect(html).toContain('Keep pin')
    expect(html).toContain('Not now')
    expect(html).toContain('A plan')
    expect(html).toContain('_plans/p.md')
  })

  test('an HQ that does not report its reads shows no marks and no count line', async () => {
    const html = await inRouter(createElement(PinsPageView, { notes: [pin('Notebooks/a.md')], onUnpin: noop, onKeepPin: noop, onNotNow: noop }))
    expect(html).not.toContain('HQ reads')
    expect(html).toContain('Unpin')
  })
})

describe('Vault home open matters', () => {
  test('one short row to the Tasks away page, and nothing when nothing waits', async () => {
    const row = await inRouter(createElement(OpenMattersRowView, { briefing: { mode: 'enforce', needs_you_total: 3 } as never }))
    expect(row).toContain('3 things are waiting on you')
    expect(row).toContain('href="/tasks/away"')
    expect(renderToStaticMarkup(createElement(OpenMattersRowView, { briefing: { mode: 'enforce', needs_you_total: 0 } as never }))).toBe('')
    expect(renderToStaticMarkup(createElement(OpenMattersRowView, { briefing: undefined }))).toBe('')
  })
})
