import { describe, expect, test } from 'bun:test'
import { contextTokensLabel, type PickModel } from './modelApi'

const model = (over: Partial<PickModel>): PickModel => ({
  id: 'a',
  name: 'A',
  vendor: null,
  context: null,
  million: false,
  preview: false,
  declared: false,
  active: false,
  ...over,
})

describe('contextTokensLabel', () => {
  test('a 1M variant says so whatever number Copilot lists', () => {
    expect(contextTokensLabel(model({ million: true, context: 936000 }))).toEqual({ kind: 'm' })
  })
  test('a smaller window is rounded to thousands', () => {
    expect(contextTokensLabel(model({ context: 200000 }))).toEqual({ kind: 'k', k: 200 })
    expect(contextTokensLabel(model({ context: 128000 }))).toEqual({ kind: 'k', k: 128 })
  })
  test('no context is no label, never zero', () => {
    expect(contextTokensLabel(model({}))).toBeNull()
    expect(contextTokensLabel(model({ context: 300 }))).toEqual({ kind: 'k', k: 1 })
  })
})
