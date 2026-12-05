import { describe, expect, test } from 'bun:test'
import { createElement, type ReactElement } from 'react'
import { RouterProvider, createMemoryHistory, createRootRoute, createRouter } from '@tanstack/react-router'
import { renderToStaticMarkup } from 'react-dom/server'
import { parseDetail, parseNotes, parseTopic, type TopicDetail } from '~/lib/topicsApi'
import { parseNoteTopics } from '~/lib/topicRef'
import { actionWords } from '~/lib/topicActions'
import { HqHttpError } from '~/lib/hqAuth'
import { TopicNotesSection } from './TopicNotesSection'
import { TopicsRowView, homeTopics } from './TopicsRow'

async function inRouter(view: ReactElement): Promise<string> {
  const router = createRouter({ routeTree: createRootRoute({ component: () => view }), history: createMemoryHistory({ initialEntries: ['/'] }) })
  await router.load()
  return renderToStaticMarkup(createElement(RouterProvider, { router }))
}

const topicRaw = (id: string, name: string, over: Record<string, unknown> = {}) => ({
  id,
  tag: name.toLowerCase().replace(/ /g, '-'),
  name,
  state: 'open',
  message_count: 12,
  last_activity_at: '2026-12-05T10:00:00Z',
  created_at: '2026-12-01T10:00:00Z',
  ...over,
})

const detailRaw = (over: Record<string, unknown> = {}) => ({
  topic: topicRaw('t1', 'Agent HQ'),
  stretches: 1,
  tasks: [],
  sessions: [],
  pull_requests: [],
  related: [],
  notes: {
    items: [
      { path: 'Notebooks/Projects/Agent-HQ/Release plan.md', title: 'Release plan', mtime: '2026-12-05T09:00:00Z', source: 'owner' },
      { path: 'Notebooks/Projects/Agent-HQ/Update system.md', title: '', mtime: '2026-11-20T09:00:00Z', source: 'task' },
      { path: 'Notebooks/Projects/Agent-HQ/Runs/Log.md', title: 'Log', mtime: '', source: 'folder' },
    ],
    total: 3,
    partial: false,
  },
  folders: ['Notebooks/Projects/Agent-HQ/Runs'],
  ...over,
})

describe('a topic as the Vault reads it', () => {
  test('the page carries its notes and bound folders; an old server has neither', () => {
    const d = parseDetail(detailRaw())!
    expect(d.notes?.items.map((n) => n.source)).toEqual(['owner', 'task', 'folder'])
    expect(d.notes?.total).toBe(3)
    expect(d.folders).toEqual(['Notebooks/Projects/Agent-HQ/Runs'])
    const old = parseDetail({ topic: topicRaw('t1', 'Agent HQ'), stretches: 0 })!
    expect(old.notes).toBeUndefined()
    expect(old.folders).toEqual([])
  })

  test('a note with no path is skipped and an unknown source reads as a folder note', () => {
    const n = parseNotes({ items: [{ title: 'x' }, { path: 'Notebooks/a.md', source: 'from_the_future' }, 5], total: 9, partial: true })!
    expect(n.items).toEqual([{ path: 'Notebooks/a.md', title: '', mtime: '', source: 'folder' }])
    expect(n.total).toBe(9)
    expect(n.partial).toBe(true)
    expect(parseNotes({ nope: 1 })).toBeNull()
  })

  test('the topics on a note answer are refs; anything else is none', () => {
    expect(parseNoteTopics([{ id: 't1', tag: 'agent-hq', name: 'Agent HQ' }, { id: 'x' }, null])).toEqual([{ id: 't1', tag: 'agent-hq', name: 'Agent HQ' }])
    expect(parseNoteTopics(undefined)).toEqual([])
  })

  test('the refusals of the notes routes are said in words, never as a code', () => {
    expect(actionWords(new HqHttpError('bad_path', 422))).toBe("That note or folder can't go in a topic.")
    expect(actionWords(new HqHttpError('unknown_note', 404))).toBe('That note is gone.')
  })
})

describe('the Notes section of a topic', () => {
  const section = (d: TopicDetail) => inRouter(createElement(TopicNotesSection, { detail: d, onChanged: () => undefined }))

  test('lists each note with where it sits and how it came in, and each followed folder', async () => {
    const out = await section(parseDetail(detailRaw())!)
    for (const line of ['Release plan', 'Added by you', 'From a task', 'From a folder', 'Update system', 'Take Release plan out of this topic', 'Stop following Runs', 'Add a note', 'Follow a folder']) expect(out).toContain(line)
    // A title that is blank falls back to the file name; the Notebooks root is never part of a trail.
    expect(out).not.toContain('Notebooks ›')
    expect(out).toContain('Projects › Agent-HQ')
  })

  test('says so when there is nothing yet, and while HQ is still reading the Vault', async () => {
    const out = await section(parseDetail(detailRaw({ notes: { items: [], total: 0, partial: true }, folders: [] }))!)
    expect(out).toContain('No notes yet. Add one, or follow a folder.')
    expect(out).toContain('HQ is still reading the Vault. More notes may show up.')
    expect(out).toContain('No folder is followed.')
  })

  test('offers Show more only while notes are left', async () => {
    const some = await section(parseDetail(detailRaw({ notes: { items: [{ path: 'Notebooks/a.md', title: 'A', mtime: '', source: 'owner' }], total: 14, partial: false } }))!)
    expect(some).toContain('Show more')
    expect(await section(parseDetail(detailRaw())!)).not.toContain('Show more')
  })
})

describe('the Topics row on Vault home', () => {
  const topics = [
    parseTopic(topicRaw('a', 'Old one', { last_activity_at: '2026-11-01T00:00:00Z' }))!,
    parseTopic(topicRaw('b', 'Newest', { last_activity_at: '2026-12-05T00:00:00Z' }))!,
    parseTopic(topicRaw('c', 'Settled one', { state: 'settled', last_activity_at: '2026-12-06T00:00:00Z' }))!,
  ]
  test('names open topics only, newest first, and at most six', () => {
    expect(homeTopics(topics).map((x) => x.name)).toEqual(['Newest', 'Old one'])
    const many = Array.from({ length: 9 }, (_, i) => parseTopic(topicRaw(`t${i}`, `Topic ${i}`, { last_activity_at: `2026-12-0${i + 1}T00:00:00Z` }))!)
    expect(homeTopics(many)).toHaveLength(6)
  })

  test('is a row of links with the hint for quiet ones, and nothing with no open topic', async () => {
    const out = await inRouter(createElement(TopicsRowView, { topics }))
    expect(out).toContain('Newest')
    expect(out).toContain('Quiet ones are found by #tag in search.')
    expect(out).not.toContain('Settled one')
    expect(await inRouter(createElement(TopicsRowView, { topics: [topics[2]] }))).toBe('')
  })
})
