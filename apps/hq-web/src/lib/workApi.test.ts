import { describe, expect, test } from 'bun:test'
import { toWorkItems, workDoing, workTitle, workWho } from './workApi'

const items = toWorkItems({
  items: [
    { kind: 'job', id: 't1', title: 'Find a stylus phone', state: 'working', since: '2026-11-03T08:00:00Z', now: { key: 'web_search_for', params: { query: 'stylus phone prices' } }, last: null },
    { kind: 'helper', id: 's1', title: null, agent: 'claude-code', host: 'local', state: 'working', since: '2026-11-03T08:01:00Z' },
    { kind: 'job', id: 't2', title: 'Update the server', state: 'waiting', since: '2026-11-03T07:46:00Z' },
    { kind: 'routine', id: 'x' },
    { kind: 'job' },
  ],
})
const now = Date.parse('2026-11-03T08:08:00Z')

describe('the Work list', () => {
  test('keeps jobs and helpers and drops the rest', () => {
    expect(items.map((i) => i.id)).toEqual(['t1', 's1', 't2'])
    expect(toWorkItems(null)).toEqual([])
  })

  test('says what each is doing', () => {
    expect(workDoing(items[0])).toBe('Searching the web for “stylus phone prices”…')
    expect(workDoing(items[1])).toBe('Working')
    expect(workDoing(items[2])).toBe('Waiting for you')
    expect(workDoing({ ...items[1], kind: 'job', onHelper: true })).toBe('Waiting for a helper')
  })

  test('keeps a job\'s steps it can word', () => {
    const [job] = toWorkItems({ items: [{ kind: 'job', id: 't', steps: [{ words: { key: 'web_search_for', params: { query: 'vans' } }, done: true }, { words: { key: 'no_such_step' }, done: false }] }] })
    expect(job.steps.map((s) => [s.words.key, s.done])).toEqual([['web_search_for', true]])
    expect(items[0].steps).toEqual([])
  })

  test('names a helper nobody named, and says who and how long', () => {
    expect(workTitle(items[1])).toBe('Claude Code helper')
    expect(workWho(items[0], now)).toBe('Your job, 8 min')
    expect(workWho(items[1], now)).toBe('Claude Code on this computer, 7 min')
  })

  test('names HQ\'s own helper as one that runs inside HQ', () => {
    const [own] = toWorkItems({ items: [{ kind: 'helper', id: 'r1', title: 'Read the notes', agent: 'hq', host: 'local', state: 'working' }] })
    expect(workTitle(own)).toBe('Read the notes')
    expect(workWho(own, now)).toBe("HQ's own helper, inside HQ")
  })
})
