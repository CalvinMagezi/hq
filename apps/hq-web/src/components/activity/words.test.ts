import { describe, expect, test } from 'bun:test'
import type { Thing } from '~/lib/agentActivityApi'
import { span } from '~/lib/agentActivityApi'
import { changeText, chipName, didLines, rowName } from './words'

const thing = (over: Partial<Thing> = {}): Thing => ({
  key: 'k',
  kind: 'task',
  title: 'Fix the pump',
  ref: 'WRK-1',
  who: 'pr_gemini',
  who_name: 'gemini',
  via: 'key',
  steps: [],
  changes: [],
  opened: 0,
  failed: 0,
  error: null,
  last_at: '2026-12-22T09:00:00.000Z',
  ...over,
})

describe('who', () => {
  test('a key keeps its own name and a shared key with no program says what it is', () => {
    expect(chipName({ name: 'gemini', via: 'key' })).toBe('gemini')
    expect(chipName({ name: '', via: 'shared_key' })).toBe("Key in HQ's settings")
  })
  test('helpers of one tool share a chip and keep their own name on a row', () => {
    expect(chipName({ name: 'claude', via: 'helper' })).toBe('Claude helpers')
    expect(rowName(thing({ via: 'helper', who: 'helper:claude', who_name: 'Tidy the docs' }))).toBe('Tidy the docs')
    expect(rowName(thing({ via: 'helper', who: 'helper:codex', who_name: '' }))).toBe('Codex helpers')
  })
})

describe('what they did', () => {
  test('a status move reads before and after, and replaces the bare update line', () => {
    const lines = didLines(
      thing({
        steps: [{ tool: 'task_update', words: { key: 'tasks_updated' }, count: 2, failed: 0 }],
        changes: [{ field: 'status', before: 'to_do', after: 'complete' }],
        opened: 1,
      }),
    )
    expect(lines).toEqual(['Status: To do → Done', 'Opened 1 time'])
  })
  test('long text says only that it changed, and a repeat is counted', () => {
    expect(changeText({ field: 'description', before: 'a', after: 'b' })).toBe('Description changed')
    expect(didLines(thing({ steps: [{ tool: 'task_comment_add', words: { key: 'task_commented' }, count: 3, failed: 0 }] }))).toEqual(['Commented on a task ×3'])
  })
  test('a step that only failed is not said to have happened', () => {
    expect(didLines(thing({ steps: [{ tool: 'vault_delete', words: { key: 'note_deleted' }, count: 1, failed: 1 }] }))).toEqual([])
  })
})

describe('days', () => {
  const now = new Date(2026, 11, 22, 15, 30)
  test('yesterday ends where today starts', () => {
    expect(span('yesterday', now)).toEqual({ since: new Date(2026, 11, 21).toISOString(), until: new Date(2026, 11, 22).toISOString() })
    expect(span('today', now)).toEqual({ since: new Date(2026, 11, 22).toISOString() })
    expect(span('week', now)).toEqual({ since: new Date(2026, 11, 16).toISOString() })
  })
})
