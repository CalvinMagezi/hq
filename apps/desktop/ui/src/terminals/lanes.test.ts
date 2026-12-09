import { describe, expect, test } from 'bun:test'
import { laneTime, lanesLine, ordered, progress, starter, summary } from './lanes'
import type { BrowserLane, View } from './types'

function lane(id: string, over: Partial<BrowserLane> = {}): BrowserLane {
  return {
    id,
    engine: 'ekyuma',
    title: id,
    target: 'http://localhost:3000',
    state: 'running',
    step: '',
    steps_done: 0,
    steps_total: null,
    started_at: 1000,
    ended_at: null,
    started_by: 'hq',
    trace: null,
    frame: null,
    pane: null,
    ...over,
  }
}

describe('a lane in words', () => {
  test('progress', () => {
    expect(progress(lane('a'))).toBe('')
    expect(progress(lane('a', { steps_done: 3 }))).toBe('step 3')
    expect(progress(lane('a', { steps_done: 3, steps_total: 8 }))).toBe('3 of 8')
    expect(progress(lane('a', { steps_done: 9, steps_total: 8 }))).toBe('8 of 8')
  })

  test('time since it started, or since it ended', () => {
    expect(laneTime(lane('a', { started_at: 1000 }), 1000 + 300)).toBe('5m')
    expect(laneTime(lane('a', { state: 'passed', started_at: 1000, ended_at: 1600 }), 1600 + 7200)).toBe('2h ago')
    expect(laneTime(lane('a', { started_at: 0 }), 5000)).toBe('')
  })

  test('who started it', () => {
    expect(starter(lane('a'))).toBe('Started by HQ')
    expect(starter(lane('a', { started_by: 'owner' }))).toBe('Started by you')
    expect(starter(lane('a', { started_by: 'helper:ab12' }))).toBe('Started by helper ab12')
  })
})

describe('the lanes together', () => {
  const all = [
    lane('run', { started_at: 5 }),
    lane('ok', { state: 'passed', started_at: 9, ended_at: 20 }),
    lane('bad', { state: 'failed', started_at: 8, ended_at: 20 }),
    lane('ask', { state: 'waiting', started_at: 1 }),
    lane('run2', { state: 'starting', started_at: 7 }),
  ]

  test('waiting first, then going, then a failure, then the rest', () => {
    expect(ordered(all).map((l) => l.id)).toEqual(['ask', 'run2', 'run', 'bad', 'ok'])
  })

  test('a summary in a few words, nothing when there are none', () => {
    expect(summary(all)).toBe('1 waiting for you, 2 running, 1 failed, 1 passed')
    expect(summary([])).toBe('')
    expect(summary([lane('s', { state: 'stopped' })])).toBe('1 stopped')
  })

  test('the Overview line is there only when a lane is', () => {
    const v = { layout: { version: 1, spaces: [] }, git: {}, reachable: true, panes: {}, home: '/h' } as View
    expect(lanesLine(v)).toBe('')
    expect(lanesLine({ ...v, lanes: [lane('a')] })).toBe('Browser tests: 1 running')
  })
})
