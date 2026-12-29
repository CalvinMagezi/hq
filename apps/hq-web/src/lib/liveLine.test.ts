import { describe, expect, test } from 'bun:test'
import { idleLine, liveSentence, secondsRunning, stopOffered, STOP_AFTER_MS } from './liveLine'
import { liveText, type StepWords } from './stepText'

const step = (toolName: string, status: 'running' | 'done', words?: StepWords) => ({ toolName, status, words })
const read: StepWords = { key: 'note_read_named', params: { note: 'Stock rules' } }
const fetched: StepWords = { key: 'web_fetch_site', params: { site: 'example.com' } }

describe('the live line', () => {
  test('says the step running now, and only that one', () => {
    expect(liveSentence([step('vault_read', 'done', read), step('web_fetch', 'running', fetched)])).toEqual(fetched)
  })
  test('has no sentence between steps or before the first', () => {
    expect(liveSentence([])).toBeNull()
    expect(liveSentence([step('vault_read', 'done')])).toBeNull()
  })
  test('says it in the present tense, naming what it touches', () => {
    expect(liveText(liveSentence([step('vault_read', 'running', read)])!)).toBe('Reading “Stock rules”…')
    expect(liveText(liveSentence([step('web_fetch', 'running', fetched)])!)).toBe('Reading a page on example.com…')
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
  test('between steps it names what the last step was about', () => {
    const ran: StepWords = { key: 'program_on', params: { program: 'git', host: 'laptop' } }
    expect(idleLine([step('host_run', 'done', ran)], false).key).toBe('chat_live_after_computer')
    expect(idleLine([step('vault_read', 'done', read)], false).key).toBe('chat_live_after_notes')
    expect(idleLine([step('host_run', 'done', ran), step('web_fetch', 'done', fetched)], false).key).toBe('chat_live_after_web')
  })
  test('a helper that reports later has not reported back', () => {
    expect(idleLine([step('harness_session_spawn', 'done')], false).key).toBe('chat_live_next_step')
    const later = { ...step('spawn_subagents', 'done'), inputArgs: { blocking: false } }
    expect(idleLine([later], false).key).toBe('chat_live_next_step')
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
