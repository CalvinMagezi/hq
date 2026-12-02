import { describe, expect, it } from 'bun:test'
import { appVia } from './appVia'
import { toRecordedVia } from './threadApi'

describe('appVia', () => {
  it('is the desktop app only inside its window', () => {
    expect(appVia({ __TAURI_INTERNALS__: {} })).toBe('desktop')
    expect(appVia({})).toBe('web')
    expect(appVia(undefined)).toBe('web')
  })
})

describe('toRecordedVia', () => {
  it('labels other apps and leaves the web app and unknown places alone', () => {
    expect(toRecordedVia('telegram')).toBe('telegram')
    expect(toRecordedVia('android')).toBe('android')
    expect(toRecordedVia('web')).toBeUndefined()
    expect(toRecordedVia('fridge')).toBeUndefined()
    expect(toRecordedVia(null)).toBeUndefined()
  })
})
