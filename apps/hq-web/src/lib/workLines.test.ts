import { describe, expect, test } from 'bun:test'
import { helpersLine, tasksLine } from './workLines'

describe('the Work rows', () => {
  test('say how many are open and how many wait on the person', () => {
    expect(tasksLine({ open: 4, waiting: 2 })).toBe('4 open · 2 waiting on you')
    expect(tasksLine({ open: 1, waiting: 0 })).toBe('1 open · none waiting on you')
    expect(tasksLine({ open: 0, waiting: 0 })).toBe('Nothing open')
  })
  test('count helpers that are running, and say when none wait', () => {
    const s = (status: string, agent_status = 'working') => ({ status, archived: false, reachable: true, agent_status, pending_wake: null }) as never
    expect(helpersLine([s('running'), s('exited')])).toBe('1 working here · none waiting on you')
    expect(helpersLine([s('running'), s('running', 'idle'), s('running', 'blocked')])).toBe('1 working here · 1 waiting on you')
    expect(helpersLine([s('running', 'idle')])).toBe('None working here')
    expect(helpersLine([])).toBe('None working here')
  })
})
