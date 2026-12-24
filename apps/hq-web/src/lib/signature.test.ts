import { describe, expect, test } from 'bun:test'
import { inkBox, PAD, padPoint, strokePath, toSignature } from './signature'

describe('signature pad', () => {
  test('a pointer becomes pad units and stays on the pad', () => {
    const box = { left: 10, top: 20, width: 300, height: 100 }
    expect(padPoint(160, 70, box)).toEqual([PAD.width / 2, PAD.height / 2])
    expect(padPoint(-50, 900, box)).toEqual([0, PAD.height])
  })

  test('a stroke is a path and one point is a dot', () => {
    expect(strokePath([[1, 2], [3, 4]])).toBe('M1 2L3 4')
    expect(strokePath([[1, 2]])).toBe('M1 2h0.1')
    expect(strokePath([])).toBe('')
  })

  test('the preview is framed around the ink', () => {
    expect(inkBox([[[10, 20], [30, 60]]])).toBe('2 12 36 56')
  })

  test('only a readable saved signature is drawn', () => {
    expect(toSignature({ saved: false, signature: null })).toBeNull()
    expect(toSignature({ signature: { kind: 'image', png: '"><script>' } })).toBeNull()
    expect(toSignature({ signature: { kind: 'strokes', width: 600, height: 200, strokes: [[[1, 1]], ['x']] } })).toEqual({
      kind: 'strokes',
      width: 600,
      height: 200,
      strokes: [[[1, 1]]],
    })
  })
})
