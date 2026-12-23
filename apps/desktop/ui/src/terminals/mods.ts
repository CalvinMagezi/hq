// Desktop mods in the Terminals window: painting the theme of the mod that is on, the buttons and
// keys of its actions, and the one line that asks before a new mod turns on. Everything a mod says
// goes into the page with textContent; the colors go in as CSS custom properties, which the
// window's style sheet already reads, and only after the checker in hq-mods accepted them.
import { t as say } from '../../../../hq-web/src/strings'
import type { ITheme } from '@xterm/xterm'
import type { ModAction, ModsView, ModTheme, Space, View } from './types'

const ANSI = ['black', 'red', 'green', 'yellow', 'blue', 'magenta', 'cyan', 'white'] as const

function rgb(hex: string): [number, number, number] {
  const n = parseInt(hex.slice(1), 16)
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255]
}

/** `a` moved toward `b` by `t` (0 is `a`, 1 is `b`), as `#rrggbb`. */
export function mix(a: string, b: string, t: number): string {
  const [x, y] = [rgb(a), rgb(b)]
  return '#' + x.map((c, i) => Math.round(c + (y[i] - c) * t).toString(16).padStart(2, '0')).join('')
}

/** The window's custom properties for a theme; the quieter shades are mixed from text and background. */
export function cssVars(t: ModTheme): Record<string, string> {
  const bg = t.background
  const ink = t.foreground
  return {
    '--bg': bg,
    '--side': t.sidebar ?? bg,
    '--ink': ink,
    '--accent': t.accent,
    '--muted': mix(ink, bg, 0.4),
    '--dim': mix(ink, bg, 0.62),
    '--row': mix(ink, bg, 0.9),
    '--line': mix(ink, bg, 0.94),
  }
}

/** The custom properties a theme sets, so turning it off can take every one of them back. */
export const THEME_VARS = Object.keys(cssVars({ background: '#000000', foreground: '#ffffff', accent: '#ffffff' }))

/** The terminal colors for a theme. */
export function xtermTheme(t: ModTheme): ITheme {
  const theme: ITheme = {
    background: t.background,
    foreground: t.foreground,
    cursor: t.cursor ?? t.foreground,
    selectionBackground: t.selection ?? mix(t.accent, t.background, 0.6),
  }
  const named = theme as Record<string, string>
  if (t.ansi?.length === 16) {
    ANSI.forEach((name, i) => {
      named[name] = t.ansi![i]
      named['bright' + name[0].toUpperCase() + name.slice(1)] = t.ansi![i + 8]
    })
  }
  return theme
}

/** The action whose key this press is, if any. Only Cmd with Shift and/or Option is a mod key. */
export function actionForKey(e: Pick<KeyboardEvent, 'metaKey' | 'ctrlKey' | 'shiftKey' | 'altKey' | 'code'>, actions: ModAction[]): ModAction | undefined {
  if (!e.metaKey || e.ctrlKey || !(e.shiftKey || e.altKey)) return undefined
  // `code` names the key itself (KeyU, Digit3), whatever Option or Shift makes it type.
  const m = /^(?:Key([A-Z])|Digit([0-9]))$/.exec(e.code)
  const pressed = m?.[1] ?? m?.[2]
  if (!pressed) return undefined
  return actions.find((a) => a.key && a.key.key === pressed && a.key.shift === e.shiftKey && a.key.option === e.altKey)
}

/** `~/code/hq` as the full path, with the home folder the view reports. */
export function fullFolder(folder: string, home: string): string {
  if (folder === '~') return home
  return folder.startsWith('~/') ? home.replace(/\/$/, '') + folder.slice(1) : folder
}

/** The space for an action's folder: the one whose folder is it, the active one first. */
export function spaceFor(view: View, folder: string): Space | undefined {
  const want = fullFolder(folder, view.home).replace(/\/$/, '')
  const same = (s: Space) => fullFolder(s.folder, view.home).replace(/\/$/, '') === want
  const active = view.layout.spaces.find((s) => s.id === view.layout.active)
  return active && same(active) ? active : view.layout.spaces.find(same)
}

/** Draws the mods block: one asking line per new or changed mod, then the buttons of the mods that
 * are on. Draws nothing at all when there is nothing to show. */
export function drawMods(doc: Document, el: HTMLElement, mods: ModsView, on: { set(id: string, on: boolean): void; run(a: ModAction): void }): void {
  el.replaceChildren()
  const asking = mods.rows.filter((r) => r.standing === 'new' || r.standing === 'changed')
  const broken = mods.rows.filter((r) => r.standing === 'broken')
  for (const r of asking) {
    const box = doc.createElement('div')
    box.className = 'mod-ask'
    const head = doc.createElement('p')
    head.className = 'mod-head'
    head.textContent = r.standing === 'new' ? say('term_mod_new', { name: r.name }) : say('term_mod_changed', { name: r.name })
    const list = doc.createElement('ul')
    for (const line of r.summary) {
      const li = doc.createElement('li')
      li.textContent = line
      list.append(li)
    }
    const yes = doc.createElement('button')
    yes.type = 'button'
    yes.className = 'mod-yes'
    yes.textContent = say('term_turn_on')
    yes.addEventListener('click', () => on.set(r.id, true))
    const no = doc.createElement('button')
    no.type = 'button'
    no.className = 'mod-no'
    no.textContent = r.standing === 'new' ? say('term_not_now') : say('term_turn_off')
    no.addEventListener('click', () => on.set(r.id, false))
    const buttons = doc.createElement('div')
    buttons.className = 'mod-buttons'
    buttons.append(yes, no)
    box.append(head, list, buttons)
    el.append(box)
  }
  for (const r of broken) {
    const p = doc.createElement('p')
    p.className = 'mod-broken'
    p.textContent = say('term_not_a_mod', { file: r.id, why: r.problems[0] ?? say('term_unreadable') })
    p.title = r.problems.join('\n')
    el.append(p)
  }
  if (mods.too_many) {
    const p = doc.createElement('p')
    p.className = 'mod-broken'
    p.textContent = say('term_mods_too_many')
    el.append(p)
  }
  if (mods.actions.length) {
    const row = doc.createElement('div')
    row.className = 'mod-actions'
    for (const a of mods.actions) {
      const b = doc.createElement('button')
      b.type = 'button'
      b.className = 'mod-action'
      b.textContent = a.label
      b.title = `${a.key_label ? a.key_label + ': ' : ''}${a.run}`
      b.addEventListener('click', () => on.run(a))
      row.append(b)
    }
    el.append(row)
  }
  el.hidden = el.childElementCount === 0
}

/** Paints a theme on the page, or takes the last one off. */
export function paintTheme(doc: Document, theme: ModTheme | null): void {
  const style = doc.documentElement.style
  if (!theme) {
    for (const name of THEME_VARS) style.removeProperty(name)
    return
  }
  for (const [name, value] of Object.entries(cssVars(theme))) style.setProperty(name, value)
}
