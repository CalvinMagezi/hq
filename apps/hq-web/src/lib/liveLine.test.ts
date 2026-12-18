import { describe, expect, test } from 'bun:test'
import { idleLine, liveSentence, liveText, secondsRunning, stopOffered, STOP_AFTER_MS } from './liveLine'

const step = (toolName: string, status: 'running' | 'done', inputArgs?: Record<string, unknown>) => ({ toolName, status, inputArgs })

describe('the live line', () => {
  test('says the step running now, and only that one', () => {
    const line = liveSentence([step('vault_read', 'done', { path: 'Notebooks/A.md' }), step('web_fetch', 'running', { url: 'https://www.example.com/x' })])
    expect(line?.key).toBe('step_web_fetch_site')
    expect(line?.params).toEqual({ site: 'example.com' })
  })
  test('has no sentence between steps or before the first', () => {
    expect(liveSentence([])).toBeNull()
    expect(liveSentence([step('vault_read', 'done')])).toBeNull()
  })
  test('says it in the present tense, naming what it touches', () => {
    expect(liveText(liveSentence([step('vault_read', 'running', { path: 'Notebooks/Shop/Stock rules.md' })]))).toBe('Reading “Stock rules”…')
    expect(liveText(liveSentence([step('web_fetch', 'running', { url: 'https://www.example.com/x' })]))).toBe('Reading a page on example.com…')
    expect(liveText(null)).toBeNull()
  })
  test('counts whole seconds and never goes negative', () => {
    expect(secondsRunning(1_000, 4_900)).toBe(3)
    expect(secondsRunning(5_000, 1_000)).toBe(0)
    expect(secondsRunning(undefined, 1_000)).toBe(0)
  })
  test('offers Stop after ten seconds, not before', () => {
    expect(stopOffered(0, STOP_AFTER_MS - 1)).toBe(false)
    expect(stopOffered(0, STOP_AFTER_MS)).toBe(true)
    expect(stopOffered(undefined, 99_999)).toBe(false)
  })
  test('between steps it still says what is happening', () => {
    expect(idleLine([], false).key).toBe('chat_live_reading')
    expect(idleLine([], true).key).toBe('chat_live_thinking')
    expect(idleLine([step('web_search', 'done')], false)).toEqual({ key: 'chat_live_next_step', params: { n: '1' } })
    expect(idleLine([step('spawn_subagents', 'done')], false).key).toBe('chat_live_after_helpers')
    expect(idleLine([step('spawn_subagents', 'done')], false, 2)).toEqual({ plural: 'chat_live_helpers_working', count: 2 })
  })
})

test('a step running for ninety seconds is flagged, a short one or a finished one is not', async () => {
  const { slowStepSeconds, SLOW_STEP_MS } = await import('./liveLine')
  const step = (status: 'running' | 'done', startedAt: number) => ({ toolName: 'task_list', status, startedAt })
  expect(slowStepSeconds([], 1_000_000)).toBeNull()
  expect(slowStepSeconds([step('running', 1_000_000)], 1_000_000 + SLOW_STEP_MS - 1)).toBeNull()
  expect(slowStepSeconds([step('running', 1_000_000)], 1_000_000 + SLOW_STEP_MS)).toBe(90)
  expect(slowStepSeconds([step('done', 0)], 1_000_000)).toBeNull()
})
