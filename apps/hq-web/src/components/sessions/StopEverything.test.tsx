import { expect, test } from 'bun:test'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { stopComplete, type StopEverythingResult } from '~/lib/stopEverything'
import { StopEverythingButton } from './StopEverything'

const result = (failed: string[]): StopEverythingResult => ({
  report: { commands: 1, folders: 0, sandbox_grants: 0, standing_rules: 0, unsandboxed: 0, declined: 0, helpers_stopped: 0, failed },
  summary: 'HQ took back 1 computer permission.',
})

test('the button is always in the Helpers page head and says what it does', () => {
  const html = renderToStaticMarkup(createElement(StopEverythingButton, { onClick: () => {} }))
  expect(html).toContain('aria-label="Stop everything"')
  expect(html).not.toContain('disabled')
  const page = readFileSync(join(import.meta.dir, '..', '..', 'routes', 'helpers.tsx'), 'utf8')
  expect(page).toContain('<StopEverythingButton onClick={onStopEverything} />')
  // Not tied to whether the computers answer: the permissions live on the server.
  expect(page).not.toMatch(/StopEverythingButton[^\n]*away/)
})

test('a press is complete only when no step failed', () => {
  expect(stopComplete(result([]))).toBe(true)
  expect(stopComplete(result(['helper x was not stopped']))).toBe(false)
})

test('it posts to the one route with no body', async () => {
  const calls: { url: string; method?: string; body?: unknown }[] = []
  const real = globalThis.fetch
  globalThis.fetch = (async (url: string, init?: RequestInit) => {
    calls.push({ url: String(url), method: init?.method, body: init?.body })
    return new Response(JSON.stringify(result([])), { status: 200, headers: { 'content-type': 'application/json' } })
  }) as unknown as typeof fetch
  try {
    const { stopEverythingApi } = await import('~/lib/stopEverything')
    const got = await stopEverythingApi.press()
    expect(got.summary).toContain('1 computer permission')
    expect(calls).toHaveLength(1)
    expect(calls[0].url).toContain('/api/stop-everything')
    expect(calls[0].method).toBe('POST')
    expect(calls[0].body).toBeUndefined()
  } finally {
    globalThis.fetch = real
  }
})
