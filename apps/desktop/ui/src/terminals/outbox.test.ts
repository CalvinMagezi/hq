import { describe, expect, test } from 'bun:test'
import { MAX_PIECES, Outbox } from './outbox'

/** A write that stays open until the test lets it finish, like a call to the app in flight. */
function slow() {
  const writes: string[] = []
  const open: Array<() => void> = []
  const write = (d: string) => {
    writes.push(d)
    return new Promise<void>((done) => open.push(done))
  }
  const finish = async () => {
    open.shift()?.()
    await Promise.resolve()
    await Promise.resolve()
  }
  return { writes, write, finish }
}

describe('keys on their way to the shell', () => {
  test('a held Space typed while a call is in flight stays single spaces', async () => {
    const s = slow()
    const box = new Outbox(s.write)
    for (let i = 0; i < 5; i++) box.push(' ')
    for (let i = 0; i < 5; i++) await s.finish()
    expect(s.writes).toEqual([' ', ' ', ' ', ' ', ' '])
  })

  test('order is kept, one write at a time', async () => {
    const s = slow()
    const box = new Outbox(s.write)
    box.push('ls')
    box.push('\r')
    expect(s.writes).toEqual(['ls'])
    await s.finish()
    expect(s.writes).toEqual(['ls', '\r'])
  })

  test('a failed write does not stop the ones behind it', async () => {
    const writes: string[] = []
    const box = new Outbox((d) => {
      writes.push(d)
      return d === 'a' ? Promise.reject(new Error('gone')) : Promise.resolve()
    })
    box.push('a')
    box.push('b')
    await new Promise((r) => setTimeout(r, 0))
    expect(writes).toEqual(['a', 'b'])
  })

  test('a stalled app gets the backlog as one write to catch up', async () => {
    const s = slow()
    const box = new Outbox(s.write)
    for (let i = 0; i < MAX_PIECES + 10; i++) box.push('x')
    await s.finish()
    expect(s.writes.length).toBe(2)
    expect(s.writes[1]?.length).toBe(MAX_PIECES + 9)
  })

  test('an empty piece is not written', () => {
    const s = slow()
    new Outbox(s.write).push('')
    expect(s.writes).toEqual([])
  })
})
