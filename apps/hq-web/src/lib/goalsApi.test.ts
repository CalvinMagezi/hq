import { describe, expect, test } from 'bun:test'
import { sortGoals, type GoalSummary } from './goalsApi'

const goal = (id: string, state: string) => ({ id, state }) as GoalSummary

describe('sortGoals', () => {
  test('puts running goals first and finished ones last', () => {
    const order = sortGoals([goal('a', 'met'), goal('b', 'paused'), goal('c', 'active'), goal('d', 'waiting_on_owner')]).map((g) => g.id)
    expect(order).toEqual(['c', 'd', 'b', 'a'])
  })
})
