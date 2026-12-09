import { expect, test } from 'bun:test'
import { closeKeyDoes, isTerminalInput, shouldClick, type KeyLike, type Pressable } from './keyboard'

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
  const base = { helperOpen: false, panelOpen: false, hasAgent: false, asked: false }
  expect(closeKeyDoes(base)).toBe('close')
  expect(closeKeyDoes({ ...base, panelOpen: true, hasAgent: true })).toBe('panel')
  expect(closeKeyDoes({ ...base, helperOpen: true, panelOpen: true })).toBe('helper')
  expect(closeKeyDoes({ ...base, hasAgent: true })).toBe('ask')
  expect(closeKeyDoes({ ...base, hasAgent: true, asked: true })).toBe('close')
})
