import { afterEach, describe, expect, mock, test } from 'bun:test'
import { copyOnThisDevice } from './sentApi'

const real = { clipboard: (navigator as { clipboard?: unknown } | undefined)?.clipboard }
const setClipboard = (value: unknown) => Object.defineProperty(navigator, 'clipboard', { value, configurable: true })

describe('copyOnThisDevice', () => {
  afterEach(() => {
    delete (globalThis as { HQClipboard?: unknown }).HQClipboard
    setClipboard(real.clipboard)
  })

  test('uses the phone app when it is there, and says a password is one', async () => {
    const copy = mock(() => true)
    ;(globalThis as { HQClipboard?: unknown }).HQClipboard = { copy }
    expect(await copyOnThisDevice('example', true)).toBe(true)
    expect(copy).toHaveBeenCalledWith('example', true)
  })

  test('writes to the browser clipboard otherwise', async () => {
    const writeText = mock(() => Promise.resolve())
    setClipboard({ writeText })
    expect(await copyOnThisDevice('example', false)).toBe(true)
    expect(writeText).toHaveBeenCalledWith('example')
  })

  test('says so when it cannot', async () => {
    setClipboard(undefined)
    expect(await copyOnThisDevice('example', false)).toBe(false)
  })
})
