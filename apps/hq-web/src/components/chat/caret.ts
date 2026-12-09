/** What a box needs for its caret to be put right: its words and where the caret and selection sit. */
export interface CaretBox {
  value: string
  selectionStart: number | null
  selectionEnd: number | null
  setSelectionRange(start: number, end: number): void
}

/**
 * A box that opens holding a kept draft starts with its caret at the very beginning (the words were
 * put in, not typed), so the next thing typed lands in front of them. When the caret sits at the
 * start with nothing selected, move it to the end. A caret the person placed anywhere else, and a
 * selection, are left alone.
 */
export function caretToEndOfKeptDraft(box: CaretBox | null | undefined): void {
  if (!box || box.value.length === 0) return
  if (box.selectionStart !== 0 || box.selectionEnd !== 0) return
  box.setSelectionRange(box.value.length, box.value.length)
}
