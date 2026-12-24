import { readFileSync } from 'node:fs'
import { expect, test } from 'bun:test'
import { mayWarm, WARM_ROUTES } from './warmScreens'

test('every warmed screen is a real route', () => {
  const tree = readFileSync(new URL('../routeTree.gen.ts', import.meta.url), 'utf8')
  const byId = tree.slice(tree.indexOf('export interface FileRoutesById'))
  for (const id of WARM_ROUTES) expect(byId).toContain(`'${id}':`)
})

test('a data saver or a very slow link is left alone', () => {
  expect(mayWarm(undefined)).toBe(true)
  expect(mayWarm({ effectiveType: '3g' })).toBe(true)
  expect(mayWarm({ saveData: true })).toBe(false)
  expect(mayWarm({ effectiveType: 'slow-2g' })).toBe(false)
})
