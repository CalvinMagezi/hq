import { describe, expect, test } from 'bun:test'
import { renderToStaticMarkup } from 'react-dom/server'
import { createElement } from 'react'
import { liveText, stepLines, stepText, toStepWords, wordsFor } from './stepText'
import { ToolCallBlock } from '~/components/chat/ToolCallBlock'
import type { ToolStep } from '~/store/threadStore'

describe("HQ's words for a step", () => {
  test('a key and its names become the sentence, done or running', () => {
    const words = toStepWords({ key: 'note_read_named', params: { note: 'Roadmap' } })!
    expect(stepText(words)).toBe('Read “Roadmap”')
    expect(liveText(words)).toBe('Reading “Roadmap”…')
  })

  test('a step HQ sent no words for, or words this page does not know, still names its tool', () => {
    expect(toStepWords({ key: 'from_a_newer_hq' })).toBeUndefined()
    expect(toStepWords('nonsense')).toBeUndefined()
    expect(stepText(wordsFor({ toolName: 'system_clock' }))).toBe('Used system clock')
  })

  test('a run of the same line is said once, different lines all stay', () => {
    const tasks = { toolName: 'task_list', words: { key: 'tasks_checked' } }
    const search = (query: string) => ({ toolName: 'web_search', words: { key: 'web_search_for', params: { query } } })
    expect(stepLines([tasks, tasks, search('a'), search('b'), tasks]).map(stepText)).toEqual([
      'Checked your tasks',
      'Searched the web for “a”',
      'Searched the web for “b”',
      'Checked your tasks',
    ])
  })
})

describe('the What I did block', () => {
  const step = (id: string, toolName: string, key: string): ToolStep => ({
    toolCallId: id, toolName, status: 'done', startedAt: 0, durationMs: 1200, progressMessages: [], words: { key },
  })

  test('folded, it counts the lines and shows no tool names', () => {
    const html = renderToStaticMarkup(
      createElement(ToolCallBlock, { steps: [step('a', 'web_search', 'web_search'), step('b', 'web_fetch', 'web_fetch'), step('c', 'web_fetch', 'web_fetch')] }),
    )
    expect(html).toContain('2 steps')
    expect(html).not.toContain('web_search')
    expect(html).not.toContain('web_fetch')
  })
})
