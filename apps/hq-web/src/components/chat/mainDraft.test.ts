import { beforeEach, describe, expect, test } from 'bun:test'
import { NEW_CHAT_KEY, mainDraftKey } from './draftStore'
import { useThreadStore } from '~/store/threadStore'

describe('where "Ask HQ" leaves the words', () => {
  beforeEach(() => useThreadStore.setState({ threads: [] }))

  test('in the main chat once HQ has said which it is', () => {
    useThreadStore.setState({
      threads: [
        { threadId: 'old', title: 'Old', updatedAt: 1 },
        { threadId: 'main1', title: 'Main', updatedAt: 2, main: true },
      ] as never,
    })
    expect(mainDraftKey()).toBe('main1')
  })

  test('in the box of a chat that does not exist yet on an HQ with no main chat', () => {
    expect(mainDraftKey()).toBe(NEW_CHAT_KEY)
  })
})
