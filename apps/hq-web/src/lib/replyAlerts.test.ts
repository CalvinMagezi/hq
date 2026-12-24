import { describe, expect, test } from 'bun:test'
import { replyAlert } from './replyAlerts'

describe('replyAlert', () => {
  test('says only that HQ answered, never the reply', () => {
    const { title, options } = replyAlert()
    expect(title).toBe('HQ answered')
    expect(options.body).toBe('Tap to read.')
    expect(options.tag).toBe('hq-chat-reply')
    expect(JSON.stringify({ title, options })).not.toContain('secret plan')
  })

  test('a burst is one line with a count, and a question is told apart from news', () => {
    expect(replyAlert(3).title).toBe('HQ answered (3)')
    const need = replyAlert(2, true)
    expect(need.title).toBe('HQ needs you (2)')
    expect(need.options.tag).toBe('hq-chat-needs')
    expect(need.options.data.kind).toBe('needs')
    // The server's push uses these tags, so a browser that gets both shows one.
    expect(replyAlert().options.data.url).toBe('/chat')
  })

  test("a reply in a topic's own chat opens the topic, and the words stay the same", () => {
    const { title, options } = replyAlert(1, false, { id: 't 1', tag: 'farm', name: 'Farm plan' })
    expect(options.data.url).toBe('/topics/t%201')
    expect(title).toBe('HQ answered')
    expect(JSON.stringify(options)).not.toContain('Farm plan')
  })
})
