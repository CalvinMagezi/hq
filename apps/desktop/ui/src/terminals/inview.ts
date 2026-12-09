// Keeping the row that is on show inside a list that scrolls.

/** The scroll position that brings an item fully into a box, moving as little as it can. `top` is how
 * far the box is scrolled, `height` how tall it is; the item sits at `at` with height `size`, both
 * measured in the box's own scrolled content. An item taller than the box lines up at its top. */
export function scrollToShow(top: number, height: number, at: number, size: number): number {
  if (size >= height || at < top) return Math.max(0, at)
  if (at + size > top + height) return at + size - height
  return top
}
