// The window's text colours must stay readable on the surfaces they sit on (WCAG AA, 4.5:1). Read
// from the stylesheet itself so a colour changed there is checked here.
import { describe, expect, test } from 'bun:test'
import { readFileSync } from 'node:fs'

const css = readFileSync(new URL('../../terminals.css', import.meta.url), 'utf8')

function variable(name: string): string {
  const m = css.match(new RegExp(`--${name}:\\s*(#[0-9a-fA-F]{6})`))
  if (!m) throw new Error(`--${name} not found in terminals.css`)
  return m[1]
}

function channel(c: number): number {
  const v = c / 255
  return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4
}

function luminance(hex: string): number {
  const n = Number.parseInt(hex.slice(1), 16)
  return 0.2126 * channel((n >> 16) & 255) + 0.7152 * channel((n >> 8) & 255) + 0.0722 * channel(n & 255)
}

export function ratio(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x)
  return (hi + 0.05) / (lo + 0.05)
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
