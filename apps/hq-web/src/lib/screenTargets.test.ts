import { describe, expect, test } from 'bun:test'
import { screenTargets, THIS_PHONE } from './screenTargets'

describe('screenTargets', () => {
  test('lists computers, then the ready phones on any of them', () => {
    const found = screenTargets([
      { host: 'desk', reachable: true, supported: true, phones: [{ serial: 'A1', model: 'Note', state: 'ready' }] },
      // A computer with no screen of its own still shows its phone.
      {
        host: 'shed',
        reachable: true,
        supported: false,
        phones: [
          { serial: 'B2', model: 'Old', state: 'unauthorized' },
          { serial: 'C3', model: 'Spare', state: 'ready' },
        ],
      },
    ])
    expect(found.map((t) => t.id)).toEqual(['desk', 'desk/A1', 'shed/C3'])
    expect(found[1]).toMatchObject({ host: 'desk', phone: 'A1', android: true, canAct: true })
  })
})

test('the phone HQ runs on is a phone, with no computer beside it', () => {
  const [own] = screenTargets([{ host: THIS_PHONE, reachable: true, supported: true, platform: 'android' }])
  expect(own).toMatchObject({ id: THIS_PHONE, host: THIS_PHONE, android: true, canAct: true })
})
