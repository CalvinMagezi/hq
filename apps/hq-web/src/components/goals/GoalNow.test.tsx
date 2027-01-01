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
})
