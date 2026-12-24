import { afterEach, beforeEach, expect, test } from 'bun:test'
import { EARLY_HELLO_KEY } from './earlyHello'
import { fetchHello } from './hello'
import { resetForTest } from './savedCopy'

const realFetch = globalThis.fetch
// Another test file may have left the saved copy keyed to a different HQ; a hello from "abc" would then try
// to reload the page (no window here), fail, and answer null. Each test starts as a page that has seen "abc".
beforeEach(() => resetForTest('abc'))
afterEach(() => {
  globalThis.fetch = realFetch
})

const body = { hq_id: 'abc', version: '1', edition: 'full', min_client: 1, starting: null }

test('hellos asked at the same moment share one request', async () => {
  let calls = 0
  globalThis.fetch = (async () => {
    calls++
    await new Promise((r) => setTimeout(r, 10))
    return new Response(JSON.stringify(body), { headers: { 'content-type': 'application/json' } })
  }) as unknown as typeof fetch
  const [a, b, c] = await Promise.all([fetchHello(), fetchHello(new AbortController().signal), fetchHello()])
  expect(calls).toBe(1)
  expect(a?.hq_id).toBe('abc')
  expect(b?.hq_id).toBe('abc')
  expect(c?.hq_id).toBe('abc')
  await fetchHello()
  expect(calls).toBe(2)
})

test('an aborted caller gets null and the others still get the answer', async () => {
  globalThis.fetch = (async () => {
    await new Promise((r) => setTimeout(r, 10))
    return new Response(JSON.stringify(body))
  }) as unknown as typeof fetch
  const ac = new AbortController()
  const gone = fetchHello(ac.signal)
  const kept = fetchHello()
  ac.abort()
  expect(await gone).toBeNull()
  expect((await kept)?.hq_id).toBe('abc')
  expect(await fetchHello(ac.signal)).toBeNull()
})

test("the answer to the page's own first hello serves the readers that start with it, then HQ is asked again", async () => {
  let calls = 0
  globalThis.fetch = (async () => {
    calls++
    return new Response(JSON.stringify(body))
  }) as unknown as typeof fetch
  const realNow = Date.now
  const g = globalThis as { window?: unknown }
  const hadWindow = 'window' in g
  const w = (g.window ??= {}) as Record<string, unknown>
  w[EARLY_HELLO_KEY] = Promise.resolve(new Response(JSON.stringify(body)))
  try {
    expect((await fetchHello())?.hq_id).toBe('abc')
    expect((await fetchHello())?.hq_id).toBe('abc')
    expect(calls).toBe(0)
    Date.now = () => realNow() + 4_000
    await fetchHello()
    expect(calls).toBe(1)
  } finally {
    Date.now = realNow
    if (!hadWindow) delete g.window
  }
})
