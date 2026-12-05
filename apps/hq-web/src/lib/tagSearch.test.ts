import { describe, expect, test } from 'bun:test'
import { matchNotes, parseTagQuery } from './tagSearch'
import type { TopicNote } from './topicsApi'

const note = (path: string, title = ''): TopicNote => ({ path, title, mtime: '', source: 'owner' })

describe('a #tag query', () => {
  test('starts with the tag; what follows is the words', () => {
    expect(parseTagQuery('#agent-hq')).toEqual({ tag: 'agent-hq', words: '' })
    expect(parseTagQuery('  #Agent-HQ release plan ')).toEqual({ tag: 'agent-hq', words: 'release plan' })
  })

  test('a hash in the middle, a bare hash and plain words are the ordinary search', () => {
    for (const q of ['release #agent-hq', '#', '# agent', 'agent-hq', '', '#-x']) expect(parseTagQuery(q)).toBeNull()
  })
})

describe('the notes of a topic narrowed by words', () => {
  const notes = [note('Notebooks/Projects/Agent-HQ/Release plan.md', 'Release plan'), note('Notebooks/Projects/Agent-HQ/Update system.md', ''), note('Notebooks/Projects/Agent-HQ/Runs/Log.md', 'Log')]

  test('no words keeps every note', () => {
    expect(matchNotes(notes, '', new Set())).toHaveLength(3)
  })

  test('every word must be in the title or the path; case is ignored', () => {
    expect(matchNotes(notes, 'RELEASE plan', new Set()).map((n) => n.title)).toEqual(['Release plan'])
    expect(matchNotes(notes, 'update', new Set()).map((n) => n.path)).toEqual(['Notebooks/Projects/Agent-HQ/Update system.md'])
    expect(matchNotes(notes, 'release runs', new Set())).toEqual([])
  })

  test('a note the Vault search found for the words stays, even when its title does not hold them', () => {
    const found = new Set(['Notebooks/Projects/Agent-HQ/Runs/Log.md'])
    expect(matchNotes(notes, 'verification', found).map((n) => n.title)).toEqual(['Log'])
  })
})
