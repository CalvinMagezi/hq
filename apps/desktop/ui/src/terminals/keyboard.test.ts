import { expect, test } from 'bun:test'
import { closeKeyDoes, closesEndedPane, isTerminalInput, isTextField, shouldClick, type KeyLike, type Pressable, mayTakeKeyboard } from './keyboard'

const press = (key: string, extra: Partial<KeyLike> = {}): KeyLike => ({ key, ctrlKey: false, metaKey: false, altKey: false, shiftKey: false, defaultPrevented: false, repeat: false, ...extra })
const el = (tagName: string, role: string | null): Pressable => ({ tagName, getAttribute: (n) => (n === 'role' ? role : null) })

test('Enter and Space click a row that says it is a button', () => {
  expect(shouldClick(press('Enter'), el('DIV', 'button'))).toBe(true)
  expect(shouldClick(press(' '), el('DIV', 'button'))).toBe(true)
})

test('other keys, and keys with a modifier, do nothing', () => {
  expect(shouldClick(press('a'), el('DIV', 'button'))).toBe(false)
  expect(shouldClick(press('Enter', { metaKey: true }), el('DIV', 'button'))).toBe(false)
  expect(shouldClick(press('Enter', { shiftKey: true }), el('DIV', 'button'))).toBe(false)
  expect(shouldClick(press('Enter', { ctrlKey: true }), el('DIV', 'button'))).toBe(false)
  expect(shouldClick(press('Enter', { altKey: true }), el('DIV', 'button'))).toBe(false)
})

test('a held key does not click again and again', () => {
  expect(shouldClick(press('Enter', { repeat: true }), el('DIV', 'button'))).toBe(false)
})

test('real buttons, fields and links keep their own behaviour', () => {
  expect(shouldClick(press('Enter'), el('BUTTON', 'button'))).toBe(false)
  expect(shouldClick(press('Enter'), el('INPUT', null))).toBe(false)
  expect(shouldClick(press(' '), el('TEXTAREA', null))).toBe(false)
  expect(shouldClick(press('Enter'), el('A', 'button'))).toBe(false)
  expect(shouldClick(press('Enter'), el('DIV', null))).toBe(false)
  expect(shouldClick(press('Enter'), null)).toBe(false)
})

test('a key the page already handled is left alone', () => {
  expect(shouldClick(press('Enter', { defaultPrevented: true }), el('DIV', 'button'))).toBe(false)
})

test('only the terminal\'s own input is let go of when a terminal is covered', () => {
  const withClass = (c: string) => ({ classList: { contains: (n: string) => n === c } })
  expect(isTerminalInput(withClass('xterm-helper-textarea'))).toBe(true)
  expect(isTerminalInput(withClass('find'))).toBe(false)
  expect(isTerminalInput(null)).toBe(false)
  expect(isTerminalInput({})).toBe(false)
})

test('Cmd W puts a cover away before it touches a shell, and asks before ending an agent', () => {
  const base = { helperOpen: false, panelOpen: false, hasAgent: false }
  expect(closeKeyDoes(base)).toBe('close')
  expect(closeKeyDoes({ ...base, panelOpen: true, hasAgent: true })).toBe('panel')
  expect(closeKeyDoes({ ...base, helperOpen: true, panelOpen: true })).toBe('helper')
  expect(closeKeyDoes({ ...base, hasAgent: true })).toBe('ask')
})

test('a pane whose program ended closes on a real key, not on a modifier or a Cmd shortcut', () => {
  expect(closesEndedPane({ key: 'a', metaKey: false })).toBe(true)
  expect(closesEndedPane({ key: 'Enter', metaKey: false })).toBe(true)
  expect(closesEndedPane({ key: 'Escape', metaKey: false })).toBe(true)
  expect(closesEndedPane({ key: 'Meta', metaKey: true })).toBe(false)
  expect(closesEndedPane({ key: 'Shift', metaKey: false })).toBe(false)
  expect(closesEndedPane({ key: 'Alt', metaKey: false })).toBe(false)
  expect(closesEndedPane({ key: 'Control', metaKey: false })).toBe(false)
  expect(closesEndedPane({ key: 'c', metaKey: true })).toBe(false)
  expect(closesEndedPane({ key: 'Tab', metaKey: true })).toBe(false)
})

test('a name, folder or find field is a text field, the terminal\'s own input is not', () => {
  expect(isTextField({ tagName: 'INPUT' })).toBe(true)
  expect(isTextField({ tagName: 'input' })).toBe(true)
  expect(isTextField({ tagName: 'TEXTAREA', classList: { contains: () => false } })).toBe(true)
  expect(isTextField({ tagName: 'TEXTAREA', classList: { contains: (n) => n === 'xterm-helper-textarea' } })).toBe(false)
  expect(isTextField({ tagName: 'DIV' })).toBe(false)
  expect(isTextField(null)).toBe(false)
})

test('a poll picks the keyboard up only where nothing has it; a click may move it, never out of a field', () => {
  const terminal = { tagName: 'TEXTAREA', classList: { contains: (n: string) => n === 'xterm-helper-textarea' } }
  const question = { tagName: 'TEXTAREA', classList: { contains: () => false } }
  for (const asked of [true, false]) {
    expect(mayTakeKeyboard(question, asked)).toBe(false)
    expect(mayTakeKeyboard({ tagName: 'INPUT' }, asked)).toBe(false)
    expect(mayTakeKeyboard(terminal, asked)).toBe(true)
    expect(mayTakeKeyboard({ tagName: 'BODY' }, asked)).toBe(true)
    expect(mayTakeKeyboard(null, asked)).toBe(true)
  }
  expect(mayTakeKeyboard({ tagName: 'DIV' }, false)).toBe(false)
  expect(mayTakeKeyboard({ tagName: 'DIV' }, true)).toBe(true)
})
