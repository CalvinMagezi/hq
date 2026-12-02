import { describe, expect, it } from 'bun:test'
import { SWIPE_REPLY_PX, swipeReplies } from './useSwipeToReply'

describe('swipe to reply', () => {
  it('replies on a long, flat drag to the right', () => {
    expect(swipeReplies(SWIPE_REPLY_PX, 4)).toBe(true)
    expect(swipeReplies(SWIPE_REPLY_PX + 30, 20)).toBe(true)
  })

  it('leaves short drags, drags to the left and scrolls alone', () => {
    expect(swipeReplies(SWIPE_REPLY_PX - 1, 0)).toBe(false)
    expect(swipeReplies(-80, 0)).toBe(false)
    expect(swipeReplies(SWIPE_REPLY_PX + 4, 90)).toBe(false)
  })
})
