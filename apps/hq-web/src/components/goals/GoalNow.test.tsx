import { describe, expect, test } from 'bun:test'
import { renderToStaticMarkup } from 'react-dom/server'
import type { Goal, GoalNow as Now } from '~/lib/goalsApi'
import { GoalNow } from './GoalNow'

const page = (now: Partial<Now>) => {
  const goal = { id: 'goal-1', waiting_on_you: [], pause_reason: null, now: { kind: 'idle', working: [], next: null, updated_at: null, ...now } } as unknown as Goal
  return renderToStaticMarkup(<GoalNow goal={goal} busy={false} onKeepGoing={() => {}} onResume={() => {}} />)
}

describe('the first card of a goal', () => {
  test('says a goal out of helper starts is stopped and offers to go on', () => {
    const html = page({ kind: 'out_of_starts' })
    expect(html).toContain('Stopped. Nothing is working on this.')
    expect(html).toContain('Let it keep going')
    expect(html).not.toContain('You have nothing to do.')
  })

  test('names who is on which step', () => {
    const html = page({ kind: 'working', working: [{ step: 'Book the hall', agent: 'claude-code', computer: 'laptop', since: 0 }] })
    expect(html).toContain('1 helper is on it.')
    expect(html).toContain('Book the hall')
    expect(html).toContain('Claude Code on laptop')
    expect(html).toContain('You have nothing to do.')
  })

  test('says what is holding a step up, and whether it is on the owner', () => {
    const html = page({
      kind: 'idle',
      blockers: [{ step: 'Book the hall', why: 'No helper could start.', next: 'Wake that computer and keep it online.', you: true }],
    })
    expect(html).toContain('What is holding it up')
    expect(html).toContain('No helper could start.')
    expect(html).toContain('Wake that computer and keep it online.')
    expect(html).not.toContain('You have nothing to do.')
  })
})
