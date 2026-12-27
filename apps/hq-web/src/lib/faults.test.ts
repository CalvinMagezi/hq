import { describe, expect, test } from 'bun:test'
import { describeFault } from './faults'

const withStack = (name: string, message: string, stack: string) => {
  const e = new Error(message)
  e.name = name
  e.stack = stack
  return e
}

describe('describeFault', () => {
  test('names the file, the line and the screen, never the whole address', () => {
    const e = withStack('TypeError', 'x is not a function', 'at f (https://hq.example.com/assets/index-Ab12Cd34.js:3:41)')
    expect(describeFault(e, '/notes/Private%20plan.md')).toEqual({
      kind: 'web_error',
      what: 'TypeError: x is not a function',
      place: 'index-Ab12Cd34.js:3:41',
      screen: '/notes',
    })
  })

  test('takes the place from the event when the error has no stack', () => {
    const e = withStack('Error', 'boom', '')
    expect(describeFault(e, '/', 'https://hq.example.com/assets/chat-Zz98Yy76.js:2:9')?.place).toBe('chat-Zz98Yy76.js:2:9')
  })

  test('leaves out the network, HQ saying no, updates, extensions and things that are not errors', () => {
    expect(describeFault(new TypeError('Failed to fetch'), '/chat')).toBeNull()
    expect(describeFault(withStack('AbortError', 'The operation was aborted.', ''), '/chat')).toBeNull()
    expect(describeFault(Object.assign(new Error('no'), { status: 403 }), '/chat')).toBeNull()
    expect(describeFault(new TypeError('Failed to fetch dynamically imported module: a.js'), '/chat')).toBeNull()
    expect(describeFault(withStack('Error', 'x', 'at chrome-extension://abc/c.js:1:1'), '/chat')).toBeNull()
    expect(describeFault('a string', '/chat')).toBeNull()
  })
})
