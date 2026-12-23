import { useCallback, useState } from 'react'

/** How many rows of a long list are drawn: `step` at first, one more `step` each time `grow` is called. A new `key` (another tab, another search) starts again. */
export function useGrowing(step: number, key: string): { limit: number; grow: () => void } {
  const [drawn, setDrawn] = useState({ key, limit: step })
  const limit = drawn.key === key ? drawn.limit : step
  const grow = useCallback(() => setDrawn((d) => ({ key, limit: (d.key === key ? d.limit : step) + step })), [key, step])
  return { limit, grow }
}

/** Shares `limit` rows out over groups in order: how many of each to draw. Groups after the last cut one get none. */
export function shareOut(sizes: number[], limit: number): number[] {
  let left = limit
  return sizes.map((n) => {
    const drawn = Math.min(n, left)
    left -= drawn
    return drawn
  })
}
