import { describe, expect, test } from 'bun:test'
import type { ThreadMessage } from '~/store/threadStore'
import { inOrder, pickable, toggled } from './topicPick'

const msg = (messageId: string, extra: Partial<ThreadMessage> = {}) => ({ messageId, role: 'user', content: 'x', createdAt: 0, ...extra }) as ThreadMessage

describe('picking messages', () => {
  test('only a saved message that is on the record can be picked', () => {
    expect(pickable(msg('m1'))).toBe(true)
    expect(pickable(msg('local-1'))).toBe(false)
    expect(pickable(msg('streamed-1'))).toBe(false)
    expect(pickable(msg('m2', { offRecord: true }))).toBe(false)
  })
  test('a second tap takes it out again, and the first set is never changed', () => {
    const one = toggled(new Set(), 'a')
    const two = toggled(one, 'b')
    expect([...two]).toEqual(['a', 'b'])
    expect([...toggled(two, 'a')]).toEqual(['b'])
    expect([...one]).toEqual(['a'])
  })
  test('they go to the server in the order they were said, whatever order they were tapped', () => {
    const list = [msg('a'), msg('b'), msg('c')]
    expect(inOrder(list, new Set(['c', 'a']))).toEqual(['a', 'c'])
    expect(inOrder(list, new Set(['zzz']))).toEqual([])
  })
})
