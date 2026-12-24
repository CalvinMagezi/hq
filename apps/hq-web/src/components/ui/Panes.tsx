import { useRef, useState, type CSSProperties, type ReactNode } from 'react'
import { t } from '~/strings'
import { usePersistedState } from '~/lib/usePersistedState'
import { acceptWidth, Splitter } from './Splitter'

export interface PanesProps {
  /** The list pane (360 from 1024 px); omit for a place that has none. */
  list?: ReactNode
  /** The open item. Below 1024 px it replaces the list while `showDetail` is set. */
  detail: ReactNode
  /** Details for the open item: docked at 320 from 1400 px, a side sheet over the detail below that while `sideOpen`. */
  side?: ReactNode
  showDetail?: boolean
  sideOpen?: boolean
  /** Hides the details pane where it is docked (from 1400 px); the place decides when to set it. */
  sideHidden?: boolean
  /** Accessible names for the panes. */
  listLabel?: string
  detailLabel?: string
  sideLabel?: string
  /** Extra classes on the grid, for a place that sets its own pane widths. */
  className?: string
  /**
   * Gives the list and the details pane a drag handle, and keeps the widths on this device under this name.
   * Without it the panes stay at their design widths.
   */
  resizeKey?: string
}

export const LIST_W = { def: 360, min: 260, max: 640 }
export const SIDE_W = { def: 320, min: 240, max: 560 }
/** What the open item keeps, however wide the other panes are dragged. */
export const DETAIL_MIN = 480

/** The width a pane may reach: its own limit, and what the others leave the open item. */
export function paneMax(limit: number, total: number, others: number): number {
  return Math.min(limit, Math.max(0, total - others - DETAIL_MIN))
}

/** The class list for `.a-panes`, the design's one layout for a list and its open item. */
export function panesClass({ list, side, showDetail, sideOpen, sideHidden, className }: Pick<PanesProps, 'list' | 'side' | 'showDetail' | 'sideOpen' | 'sideHidden' | 'className'>): string {
  return [
    'a-panes hq-panes',
    list === undefined ? 'no-list' : '',
    side === undefined ? '' : 'has-side',
    showDetail ? 'is-detail' : '',
    sideOpen ? 'side-open' : '',
    sideHidden ? 'side-hidden' : '',
    className ?? '',
  ]
    .filter(Boolean)
    .join(' ')
}

/** Whether the details pane is docked in the grid (not lying over the item as a sheet), judged by its place on screen. */
function sideDocked(grid: HTMLElement | null): boolean {
  const side = grid?.querySelector('.a-pane-side') as HTMLElement | null
  return !!side && getComputedStyle(side).position !== 'absolute'
}

/** A list, the open item and its details at every width (AlignedShell 2), from the design's pane classes. */
export function Panes({ list, detail, side, showDetail, sideOpen, sideHidden, listLabel, detailLabel, sideLabel, className, resizeKey }: PanesProps) {
  const grid = useRef<HTMLDivElement>(null)
  const key = resizeKey ?? ''
  // Null is "as the place's style draws it" (a place may set its own widths); a number is the person's choice.
  const accept = (v: unknown) => v === null || acceptWidth(v)
  const [listSaved, setListSaved] = usePersistedState<number | null>(`hq-pane-list:${key}`, null, accept)
  const [sideSaved, setSideSaved] = usePersistedState<number | null>(`hq-pane-side:${key}`, null, accept)
  // While a handle is dragged the width lives here; it is saved once, when the drag ends.
  const [live, setLive] = useState<{ list?: number; side?: number }>({})
  const listW = live.list ?? listSaved
  const sideW = live.side ?? sideSaved
  const total = () => grid.current?.clientWidth ?? 0
  const measure = (selector: string, fallback: number) => () => (grid.current?.querySelector(selector) as HTMLElement | null)?.getBoundingClientRect().width ?? fallback
  const resizable = resizeKey !== undefined
  const style: CSSProperties | undefined =
    resizable && (listW !== null || sideW !== null)
      ? ({ ...(listW !== null ? { '--list-w': `${listW}px` } : {}), ...(sideW !== null ? { '--side-w': `${sideW}px` } : {}) } as CSSProperties)
      : undefined
  return (
    <div ref={grid} className={panesClass({ list, side, showDetail, sideOpen, sideHidden, className })} style={style}>
      {list !== undefined && (
        <section className="a-pane a-pane-list" aria-label={listLabel}>
          {list}
        </section>
      )}
      <section className="a-pane a-pane-detail" aria-label={detailLabel}>
        {detail}
      </section>
      {side !== undefined && (
        <aside className="a-pane a-pane-side" aria-label={sideLabel}>
          {side}
        </aside>
      )}
      {resizable && list !== undefined && (
        <Splitter
          className="hq-split-list"
          label={t('pane_resize_list')}
          width={listW ?? LIST_W.def}
          measure={measure('.a-pane-list', LIST_W.def)}
          min={LIST_W.min}
          max={() => paneMax(LIST_W.max, total(), side !== undefined && sideDocked(grid.current) ? measure('.a-pane-side', SIDE_W.def)() : 0)}
          pane="left"
          onChange={(px) => setLive((l) => ({ ...l, list: px }))}
          onCommit={(px) => {
            setListSaved(px)
            setLive((l) => ({ ...l, list: undefined }))
          }}
          onReset={() => setListSaved(null)}
        />
      )}
      {resizable && side !== undefined && (
        <Splitter
          className="hq-split-side"
          label={t('pane_resize_side')}
          width={sideW ?? SIDE_W.def}
          measure={measure('.a-pane-side', SIDE_W.def)}
          min={SIDE_W.min}
          max={() => paneMax(SIDE_W.max, total(), list !== undefined ? measure('.a-pane-list', LIST_W.def)() : 0)}
          pane="right"
          onChange={(px) => setLive((l) => ({ ...l, side: px }))}
          onCommit={(px) => {
            setSideSaved(px)
            setLive((l) => ({ ...l, side: undefined }))
          }}
          onReset={() => setSideSaved(null)}
        />
      )}
    </div>
  )
}

/** A pane's head row: back (below 1024 px), the title, then its own buttons. */
export function PaneHead({ title, back, className = '', children }: { title: ReactNode; back?: ReactNode; className?: string; children?: ReactNode }) {
  return (
    <div className={`a-pane-head ${className}`.trim()}>
      {back}
      <h2 className="a-h3">{title}</h2>
      {children}
    </div>
  )
}
