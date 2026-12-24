// The window's text colours must stay readable on the surfaces they sit on (WCAG AA, 4.5:1). Read
// from the stylesheet itself so a colour changed there is checked here.
import { describe, expect, test } from 'bun:test'
import { readFileSync } from 'node:fs'
import { legible, ratio } from './contrast'

const css = readFileSync(new URL('../../terminals.css', import.meta.url), 'utf8')

function variable(name: string): string {
  const m = css.match(new RegExp(`--${name}:\\s*(#[0-9a-fA-F]{6})`))
  if (!m) throw new Error(`--${name} not found in terminals.css`)
  return m[1]
}

// Where text sits: the sidebar, the stage, a lit row, and a menu.
const SURFACES: Record<string, string> = { side: variable('side'), bg: variable('bg'), row: variable('row'), menu: variable('menu'), hover: variable('hover'), press: variable('press') }
const TEXT = ['ink', 'muted', 'dim', 'accent', 'warn', 'danger']

describe('text colours', () => {
  for (const name of TEXT) {
    test(`--${name} reads on every surface`, () => {
      for (const [surface, hex] of Object.entries(SURFACES)) {
        expect(ratio(variable(name), hex), `${name} on ${surface}`).toBeGreaterThanOrEqual(4.5)
      }
    })
  }

  test('the empty ring of an idle mark is visible (3:1 for a drawing)', () => {
    expect(css).toMatch(/\.ring \{[^}]*border: 1\.5px solid var\(--line-strong\)/)
    expect(ratio(variable('line-strong'), SURFACES.side)).toBeGreaterThanOrEqual(3)
    expect(ratio(variable('line-strong'), SURFACES.row)).toBeGreaterThanOrEqual(3)
  })

  test('a spinner holds still for a person who asked for less motion', () => {
    expect(css).toMatch(/prefers-reduced-motion: reduce\)\s*\{\s*\.spin\s*\{\s*animation: none/)
  })
})

describe('a colour made readable', () => {
  test('one that already reads is left as it is', () => {
    expect(legible('#ffb300', '#ffffff', ['#000000'])).toBe('#ffb300')
  })

  test('one that does not is moved toward the text only as far as it takes', () => {
    const amber = legible('#ffb300', '#2b2620', ['#fbf7ee'])
    expect(ratio(amber, '#fbf7ee')).toBeGreaterThanOrEqual(4.5)
    expect(amber).not.toBe('#2b2620')
  })

  test('when nothing on the way reads, it is the text colour', () => {
    expect(legible('#808080', '#909090', ['#888888'])).toBe('#909090')
  })
})
