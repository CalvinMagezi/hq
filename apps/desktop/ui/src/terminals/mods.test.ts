import { describe, expect, test } from 'bun:test'
import { THEME_VARS, actionForKey, cssVars, fullFolder, mix, spaceFor, xtermTheme } from './mods'
import type { ModAction, View } from './types'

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
