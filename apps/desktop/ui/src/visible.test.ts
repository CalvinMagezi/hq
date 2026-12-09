import { expect, test } from 'bun:test'
import { onShown, visibleOnly } from './visible'

test('a timer body does not run while the window is hidden, and runs again when shown', () => {
  const doc = { hidden: true }
  let runs = 0
  const tick = visibleOnly(doc, () => runs++)
  tick()
  tick()
  expect(runs).toBe(0)
  doc.hidden = false
  tick()
  expect(runs).toBe(1)
})

test('coming back into view runs the callback, going away does not', () => {
  const listeners: Array<() => void> = []
  const doc = {
    hidden: true,
    addEventListener: (_: string, f: () => void) => listeners.push(f),
    removeEventListener: (_: string, f: () => void) => listeners.splice(listeners.indexOf(f), 1),
  } as unknown as Document
  let runs = 0
  const off = onShown(doc, () => runs++)
  listeners.forEach((f) => f())
  expect(runs).toBe(0)
  ;(doc as { hidden: boolean }).hidden = false
  listeners.forEach((f) => f())
  expect(runs).toBe(1)
  off()
  expect(listeners.length).toBe(0)
})
