import { describe, expect, test } from 'bun:test'
import type { TaskItem } from '~/lib/tasksApi'
import { draftOf, draftPatch } from './taskDraft'

const task = {
  title: 'Buy seed',
  description: 'Two bags',
  tags: ['farm', 'spring'],
  assignees: ['hq'],
  due_date: '2026-03-01',
  start_date: null,
  estimate_minutes: 30,
  blocked_reason: null,
  waiting_on: null,
  long_horizon: false,
} as unknown as TaskItem

describe("a task's edit form", () => {
  test('sends nothing when nothing was changed', () => {
    expect(draftPatch(draftOf(task), draftOf(task), true)).toEqual({})
  })

  test('sends only what was changed, so a field someone else rewrote is left alone', () => {
    const opened = draftOf(task)
    expect(draftPatch(opened, { ...opened, title: 'Buy bean seed' }, false)).toEqual({ title: 'Buy bean seed' })
  })

  test('an emptied field is cleared, and lists are split', () => {
    const opened = draftOf(task)
    expect(draftPatch(opened, { ...opened, due: '', estimate: '', tags: 'farm, , beans' }, false)).toEqual({
      due_date: null,
      estimate_minutes: null,
      tags: ['farm', 'beans'],
    })
  })

  test('why it is blocked goes only with a blocked task', () => {
    const opened = draftOf(task)
    const now = { ...opened, reason: ' rain ', waiting: '' }
    expect(draftPatch(opened, now, false)).toEqual({})
    expect(draftPatch(opened, now, true)).toEqual({ blocked_reason: 'rain' })
  })
})
