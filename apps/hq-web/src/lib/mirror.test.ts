import { afterEach, describe, expect, test } from 'bun:test'
import { askForTalk, MIRROR_KEY, MIRROR_WORDS_KEY, takeMirrorWords, TALK_PATH } from './mirror'

const g = globalThis as unknown as Record<string, unknown>

function storage() {
  const m = new Map<string, string>()
  return { getItem: (k: string) => m.get(k) ?? null, setItem: (k: string, v: string) => void m.set(k, v), removeItem: (k: string) => void m.delete(k) } as unknown as Storage
}

/** A page with the tab storage and root element the mirror reads, and the marks left on it. */
function page() {
  const marks: Record<string, string> = {}
  const sessionStorage = storage()
  g.window = { sessionStorage }
  g.document = { documentElement: { setAttribute: (k: string, v: string) => void (marks[k] = v) } }
  return { sessionStorage, marks }
}

afterEach(() => {
  delete g.window
  delete g.document
})

describe('words left by the mirroring app', () => {
  test('are taken once, and the page says so', () => {
    const { sessionStorage, marks } = page()
    sessionStorage.setItem(MIRROR_KEY, '1')
    sessionStorage.setItem(MIRROR_WORDS_KEY, 'water the plants')
    expect(takeMirrorWords()).toBe('water the plants')
    expect(marks['data-mirror-words']).toBe('1')
    expect(takeMirrorWords()).toBeNull()
  })

  test('are left alone outside the app', () => {
    const { sessionStorage } = page()
    sessionStorage.setItem(MIRROR_WORDS_KEY, 'water the plants')
    expect(takeMirrorWords()).toBeNull()
  })
})

test('asking for a talk goes to the path the app takes for itself', () => {
  const asked: string[] = []
  g.window = { location: { assign: (path: string) => void asked.push(path) } }
  askForTalk()
  expect(asked).toEqual([TALK_PATH])
})
