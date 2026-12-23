import { describe, expect, test } from 'bun:test'
import { readFileSync } from 'node:fs'
import { fill, load, outputs } from '../../../../scripts/tokens/build'

describe('colour tokens', () => {
  test('the CSS and Kotlin copies are current (bun scripts/tokens/build.ts)', () => {
    for (const [path, text] of outputs()) expect(readFileSync(path, 'utf8')).toBe(text)
  })

  test('only the lines of the named region are written', () => {
    const css = ':root{\n  /* tokens:start dark */\n  --old:#000000;\n  /* tokens:end */\n  --space:4px;\n}\n'
    expect(fill(css, 'dark', '  --ink:#FFFFFF;\n')).toBe(':root{\n  /* tokens:start dark */\n  --ink:#FFFFFF;\n  /* tokens:end */\n  --space:4px;\n}\n')
    expect(() => fill(css, 'light', '')).toThrow('no tokens:start light')
  })

  test('a value that is not a colour is refused', () => {
    expect(() => load('dark: { ink: "#fff" }')).toThrow('dark.ink')
    expect(() => load('dark: { ink: "#FFFFFF" }\nterminals: { text: nothing }')).toThrow('terminals.text')
    expect(() => load('dark: {}\nlight: { ink: "#000000" }')).toThrow('light.ink')
  })
})
