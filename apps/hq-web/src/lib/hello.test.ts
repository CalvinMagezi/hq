import { afterEach, expect, test } from 'bun:test'
import { fetchHello } from './hello'

const realFetch = globalThis.fetch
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
