import { describe, expect, it } from 'vitest'
import type { ThreadMessage } from '~/store/threadStore'
import { withDays } from './dayRows'
import type { FeedRow } from './topicsFeed'

const at = (day: number, hour: number) => new Date(2026, 11, day, hour).getTime()
const said = (messageId: string, createdAt: number): FeedRow => ({
  kind: 'message',
  index: 0,
  message: { messageId, threadId: 't', role: 'user', content: messageId, createdAt } as ThreadMessage,
})
const shape = (rows: FeedRow[]) => rows.map((r) => (r.kind === 'day' ? `day ${new Date(r.at).getDate()}` : r.kind === 'message' ? r.message.messageId : r.kind))

describe('withDays', () => {
  it('labels the first message and every change of day', () => {
    expect(shape(withDays([said('a', at(23, 9)), said('b', at(23, 22)), said('c', at(24, 1))]))).toEqual(['day 23', 'a', 'b', 'day 24', 'c'])
  })

  it('does not say a day twice when the feed labelled it already', () => {
    const own: FeedRow = { kind: 'day', id: 'day:card', at: new Date(at(24, 12)).toISOString() }
    expect(shape(withDays([said('a', at(24, 9)), own, said('b', at(24, 13))]))).toEqual(['day 24', 'a', 'b'])
  })

  it('labels work rows by their first message and skips a message with no time', () => {
    const work: FeedRow = { kind: 'work', id: 'work:w', key: 's', messages: [{ messageId: 'w', createdAt: at(25, 8) } as ThreadMessage] }
    expect(shape(withDays([said('x', Number.NaN), work]))).toEqual(['x', 'day 25', 'work'])
  })
})
