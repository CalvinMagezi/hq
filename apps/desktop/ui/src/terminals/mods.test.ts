import { describe, expect, test } from 'bun:test'
import { readFileSync } from 'node:fs'
import { THEME_VARS, actionForKey, cssVars, fullFolder, spaceFor, xtermTheme } from './mods'
import { mix, ratio } from './contrast'
import type { ModAction, ModTheme, View } from './types'

const theme = { background: '#1b1612', foreground: '#eadfcf', accent: '#d79a55' }

function action(over: Partial<ModAction>): ModAction {
  return { mod: 'm', id: 'a', label: 'A', folder: '~', run: 'ls', in: 'new_tab', ...over }
}

describe('desktop mod themes', () => {
  test('colors mix toward each other', () => {
    expect(mix('#000000', '#ffffff', 0)).toBe('#000000')
    expect(mix('#000000', '#ffffff', 1)).toBe('#ffffff')
    expect(mix('#000000', '#ffffff', 0.5)).toBe('#808080')
  })

  test('a theme sets every window property, and the sidebar follows the background unless given', () => {
    const vars = cssVars(theme)
    expect(Object.keys(vars).sort()).toEqual([...THEME_VARS].sort())
    expect(vars['--bg']).toBe('#1b1612')
    expect(vars['--side']).toBe('#1b1612')
    expect(cssVars({ ...theme, sidebar: '#141110' })['--side']).toBe('#141110')
    expect(Object.values(vars).every((v) => /^#[0-9a-f]{6}$/i.test(v))).toBe(true)
  })

  const looks: Record<string, ModTheme> = {
    dark: theme,
    light: { background: '#fbf7ee', foreground: '#2b2620', accent: '#a4561a', sidebar: '#f1eadb' },
    'only just readable': { background: '#444444', foreground: '#c4c4c4', accent: '#a0a0a0' },
  }
  for (const [name, look] of Object.entries(looks)) {
    test(`a ${name} theme keeps every word readable on every surface`, () => {
      const vars = cssVars(look)
      const most = (surface: string) => ratio(look.foreground, vars[surface])
      for (const surface of ['--bg', '--side', '--row', '--menu', '--hover', '--press']) {
        for (const word of ['--muted', '--dim', '--accent', '--warn', '--danger', '--good']) {
          expect(ratio(vars[word], vars[surface]), `${word} on ${surface}`).toBeGreaterThanOrEqual(Math.min(4.5, most(surface)) - 0.01)
        }
      }
    })
  }

  test('no surface or line of the window keeps its built-in grey under a theme', () => {
    const css = readFileSync(new URL('../../terminals.css', import.meta.url), 'utf8')
    const block = css.slice(css.indexOf('tokens:start'), css.indexOf('tokens:end'))
    const own = [...block.matchAll(/(--[a-z-]+):/g)].map((m) => m[1])
    // Colours with one meaning on every look: the text on a filled button, the agent's mark, HQ's green.
    const fixed = ['--on-color', '--crab', '--brand', '--indigo']
    expect(own.filter((v) => !THEME_VARS.includes(v)).sort()).toEqual(fixed.sort())
  })

  test('the terminal gets the colors, and the 16 terminal colors only when all are given', () => {
    const plain = xtermTheme(theme) as Record<string, string>
    expect(plain.background).toBe('#1b1612')
    expect(plain.cursor).toBe('#eadfcf')
    expect(plain.red).toBeUndefined()
    const ansi = Array.from({ length: 16 }, (_, i) => '#' + i.toString(16).padStart(2, '0').repeat(3))
    const full = xtermTheme({ ...theme, ansi }) as Record<string, string>
    expect(full.black).toBe(ansi[0])
    expect(full.white).toBe(ansi[7])
    expect(full.brightBlack).toBe(ansi[8])
    expect(full.brightWhite).toBe(ansi[15])
  })
})

describe('desktop mod keys', () => {
  const tests = action({ id: 't', key: { shift: true, option: false, key: 'U' } })
  const log = action({ id: 'l', key: { shift: false, option: true, key: '3' } })
  const press = (over: Partial<KeyboardEvent>) => ({ metaKey: true, ctrlKey: false, shiftKey: false, altKey: false, code: '', ...over })

  test('a press finds its action by the key itself, with exactly its modifiers', () => {
    expect(actionForKey(press({ shiftKey: true, code: 'KeyU' }), [tests, log])).toBe(tests)
    expect(actionForKey(press({ altKey: true, code: 'Digit3' }), [tests, log])).toBe(log)
    expect(actionForKey(press({ shiftKey: true, altKey: true, code: 'KeyU' }), [tests, log])).toBeUndefined()
    expect(actionForKey(press({ code: 'KeyU' }), [tests])).toBeUndefined()
    expect(actionForKey(press({ metaKey: false, shiftKey: true, code: 'KeyU' }), [tests])).toBeUndefined()
    expect(actionForKey(press({ ctrlKey: true, shiftKey: true, code: 'KeyU' }), [tests])).toBeUndefined()
    expect(actionForKey(press({ shiftKey: true, code: 'BracketLeft' }), [tests])).toBeUndefined()
  })
})

describe('where a mod action types', () => {
  const view = {
    home: '/Users/me',
    layout: {
      version: 1,
      active: 's2',
      spaces: [
        { id: 's1', folder: '/Users/me/code/hq', tabs: [], active_tab: '' },
        { id: 's2', folder: '~/code/hq/', tabs: [], active_tab: '' },
        { id: 's3', folder: '/Users/me', tabs: [], active_tab: '' },
      ],
    },
    git: {},
    reachable: true,
    panes: {},
  } as View

  test('folders read with the home folder', () => {
    expect(fullFolder('~', '/Users/me')).toBe('/Users/me')
    expect(fullFolder('~/code', '/Users/me/')).toBe('/Users/me/code')
    expect(fullFolder('/tmp', '/Users/me')).toBe('/tmp')
  })

  test('the active space wins when it is that folder, then the first one that is', () => {
    expect(spaceFor(view, '~/code/hq')?.id).toBe('s2')
    expect(spaceFor({ ...view, layout: { ...view.layout, active: 's3' } }, '~/code/hq')?.id).toBe('s1')
    expect(spaceFor(view, '~')?.id).toBe('s3')
    expect(spaceFor(view, '~/elsewhere')).toBeUndefined()
  })
})
