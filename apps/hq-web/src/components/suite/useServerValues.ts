import { useEffect, useMemo, useState } from 'react'
import { computeSheet, type Sheet } from '~/lib/sheetCalc'
import { unworked, windowsFor } from '~/lib/sheetView'
import { fetchSheetWindow } from '~/lib/suiteApi'

/** hq's own answer for the cells the browser's formula reader cannot work out, by `row:col` of the data. */
export function useServerValues(path: string | undefined, index: number, sheet: Sheet | undefined, cells: ReturnType<typeof computeSheet>) {
  const [values, setValues] = useState<Map<string, { text: string; error: boolean; number: boolean }>>(new Map())
  const bad = useMemo(() => (sheet ? unworked(sheet, cells) : []), [sheet, cells])
  const key = useMemo(() => bad.map(([r, c]) => `${r}:${c}:${sheet?.rows[r][c]}`).join('|'), [bad, sheet])
  useEffect(() => {
    if (!path || bad.length === 0) {
      setValues(new Map())
      return
    }
    let live = true
    void Promise.all(windowsFor(bad).map((w) => fetchSheetWindow(path, index, w.row, w.col).catch(() => null))).then((views) => {
      if (!live) return
      const next = new Map<string, { text: string; error: boolean; number: boolean }>()
      for (const v of views) {
        v?.rows.forEach((row, i) =>
          row.forEach((cell, j) => {
            // The server counts the header as row 0.
            if (v.row0 + i >= 1) next.set(`${v.row0 + i - 1}:${v.col0 + j}`, { text: cell.text, error: cell.error, number: cell.number })
          }),
        )
      }
      setValues(next)
    })
    return () => {
      live = false
    }
    // `key` stands for the cells in doubt and what is typed in them.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [path, index, key])
  return values
}
