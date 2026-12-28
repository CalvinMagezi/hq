import { describe, expect, test } from 'bun:test'
import { screenStates } from './screenState'

const computer = { host: 'desk', reachable: true, supported: true }

describe('screenStates', () => {
  test('says locked, on battery and about to sleep', () => {
    const [state] = screenStates([{ ...computer, locked: true, power: { on_charger: false, battery_percent: 62 }, sleeps_in_secs: 40 }])
    expect(state.facts).toEqual([{ kind: 'locked' }, { kind: 'battery', percent: 62 }, { kind: 'sleeping' }])
  })

  test('says nothing for what is unknown, on the charger or far off', () => {
    expect(screenStates([computer])).toEqual([])
    expect(screenStates([{ ...computer, locked: false, power: { on_charger: true, battery_percent: 100 }, sleeps_in_secs: 900 }])).toEqual([])
  })

  test('keeps a computer that only has unlocks to tell', () => {
    const [state] = screenStates([{ ...computer, unlocks: [{ at: 1, from: 'phone' }] }])
    expect(state).toMatchObject({ host: 'desk', facts: [], unlocks: [{ from: 'phone' }] })
  })
})
