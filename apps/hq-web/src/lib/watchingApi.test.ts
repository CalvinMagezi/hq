import { describe, expect, it } from 'vitest'
import { toWatched, watchedAbout, watchedWhen } from './watchingApi'

const reply = {
  items: [
    { source: 'watch', id: 'w1', title: 'Zoho inbox', about: 'something new appears in Zoho (list emails)', every_minutes: 10, last: null, until: '27 Jan' },
    { source: 'routine', id: 'r1', title: 'Morning post', about: 'every day at 07:00', last: 'today 07:00' },
    { source: 'unknown', id: 'x' },
  ],
}

describe('what HQ is watching', () => {
  it('leaves out what this app does not know', () => {
    expect(toWatched(reply).map((w) => w.id)).toEqual(['w1', 'r1'])
    expect(toWatched({})).toEqual([])
  })

  it('says what each waits for and when it looks', () => {
    const [watch, routine] = toWatched(reply)
    expect(watchedAbout(watch)).toBe('Waiting until something new appears in Zoho (list emails)')
    expect(watchedWhen(watch)).toBe('Looks every 10 min · Ends 27 Jan')
    expect(watchedAbout(routine)).toBe('Runs every day at 07:00')
    expect(watchedWhen(routine)).toBe('Last run today 07:00')
  })
})
