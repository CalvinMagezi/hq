import { describe, expect, test } from 'bun:test'
import { caretToEndOfKeptDraft, type CaretBox } from './caret'

const box = (value: string, start: number | null, end: number | null): CaretBox & { at: [number, number] } => {
  const b = {
    value,
    selectionStart: start,
    selectionEnd: end,
    at: [start ?? 0, end ?? 0] as [number, number],
    setSelectionRange(s: number, e: number) {
      b.at = [s, e]
    },
  }
  return b
}

describe('the caret in a restored draft', () => {
  test('moves from the start to the end, so typing goes after the kept words', () => {
    const b = box('half a thought', 0, 0)
    caretToEndOfKeptDraft(b)
    expect(b.at).toEqual([14, 14])
  })

  test('stays where the person put it', () => {
    const b = box('half a thought', 5, 5)
    caretToEndOfKeptDraft(b)
    expect(b.at).toEqual([5, 5])
  })

  test('leaves a selection alone, even one that starts at the beginning', () => {
    const b = box('half a thought', 0, 4)
    caretToEndOfKeptDraft(b)
    expect(b.at).toEqual([0, 4])
  })

  test('does nothing for an empty box or no box', () => {
    const b = box('', 0, 0)
    caretToEndOfKeptDraft(b)
    expect(b.at).toEqual([0, 0])
    caretToEndOfKeptDraft(null)
    caretToEndOfKeptDraft(undefined)
  })
})
