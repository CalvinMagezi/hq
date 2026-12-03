import { expect, test } from 'bun:test'
import { liveAndStubs } from './chatApprovals'

test('with the pane away only the oldest request is live and the rest wait as stubs', () => {
  expect(liveAndStubs(['a', 'b', 'c'], false)).toEqual({ live: ['a'], stubs: ['b', 'c'] })
})

test('while the pane shows Needs you every request is a stub, so no request has two Allow buttons', () => {
  expect(liveAndStubs(['a', 'b'], true)).toEqual({ live: [], stubs: ['a', 'b'] })
})

test('with nothing waiting there is nothing to show', () => {
  expect(liveAndStubs([], false)).toEqual({ live: [], stubs: [] })
  expect(liveAndStubs([], true)).toEqual({ live: [], stubs: [] })
})
