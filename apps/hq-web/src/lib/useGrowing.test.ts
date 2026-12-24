import { expect, test } from 'bun:test'
import { shareOut } from './useGrowing'

test('the rows drawn are shared out over the groups in order', () => {
  expect(shareOut([10, 80, 5], 60)).toEqual([10, 50, 0])
  expect(shareOut([10, 20], 60)).toEqual([10, 20])
  expect(shareOut([], 60)).toEqual([])
})
