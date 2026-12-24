import { expect, test } from 'bun:test'
import { placeMenu } from './placeMenu'

const view = { width: 390, height: 844 }
const menu = { width: 256, height: 200 }
const button = (left: number, top: number) => ({ left, right: left + 48, top, bottom: top + 48 })

test('a menu opens under its button with the right sides lined up', () => {
  expect(placeMenu(button(300, 100), menu, view, 'end')).toEqual({ left: 92, top: 152, maxHeight: 684 })
})

test('a menu near the bottom opens upwards', () => {
  const at = placeMenu(button(300, 760), menu, view, 'end')
  expect(at.top + menu.height).toBe(756)
})

test('a menu never leaves the window at either side', () => {
  expect(placeMenu(button(0, 100), menu, view, 'end').left).toBe(8)
  expect(placeMenu(button(340, 100), menu, view, 'start').left).toBe(126)
})

test('a menu taller than the window takes the larger side and scrolls', () => {
  const at = placeMenu(button(300, 500), { width: 256, height: 2000 }, view, 'end')
  expect(at).toEqual({ left: 92, top: 8, maxHeight: 488 })
})
