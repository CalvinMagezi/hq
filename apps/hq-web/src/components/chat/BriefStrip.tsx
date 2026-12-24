import { useEffect, useState, type ReactNode } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { ChevronDown, ChevronUp, X } from 'lucide-react'
import { t, tn, type StringKey } from '~/strings'
import {
  BRIEF_QUERY_KEY,
  actOnBrief,
  chooseForSuggestion,
  fetchBrief,
  kickoffBrief,
  offeredTasks,
  parkStale,
  type Brief,
  type BriefAct,
  type SuggestionChoice,
} from '~/lib/briefsApi'
import { HqHttpError } from '~/lib/hqAuth'
import { useRefreshOn } from '~/lib/useRefreshOn'
import { readBriefFolded, writeBriefFolded } from '~/lib/briefFold'

/** One call to the server. */
type Step = { (): Promise<void> }

/** How long the line after a tap stays before the slot is free again. */
const RECEIPT_MS = 8000
const REFRESH_MS = 2 * 60 * 1000
/** Facts shown on the closed card, as on an approval card. */
const CLOSED_ROWS = 3

type Receipt = 'acked' | 'snoozed' | 'skipped' | 'started' | 'tomorrow' | 'dismissed' | 'parked'

const RECEIPT_KEY: Record<Receipt, StringKey> = {
  acked: 'brief_receipt_acked',
  snoozed: 'brief_receipt_snoozed',
  skipped: 'brief_receipt_skipped',
  started: 'brief_receipt_started',
  tomorrow: 'brief_receipt_tomorrow',
  dismissed: 'brief_receipt_dismissed',
  parked: 'brief_receipt_parked',
}

const SLOT_KEY: Record<Brief['slot'], StringKey> = {
  morning: 'brief_slot_morning',
  midday: 'brief_slot_midday',
  evening: 'brief_slot_evening',
}

function sectionTitle(section: string): string {
  const key = `brief_section_${section}` as StringKey
  const text = t(key)
  return text === key ? section : text
}

/** HQ's own reason when it refused the tap; else the line that says to try again. */
export function whyBriefFailed(err: unknown): string {
  const refused = err instanceof HqHttpError && Math.floor(err.status / 100) === 4
  return refused ? err.message : t('brief_failed')
}

export interface BriefCardProps {
  brief: Brief
  open: boolean
  /** The card is one line, its headline, until it is tapped. */
  folded: boolean
  busy: boolean
  error: string | null
  onToggle: () => void
  onFold: () => void
  onGotIt: () => void
  onSnooze: () => void
  onSkip: () => void
  /** Start every offered task, or one tapped row. */
  onStart: (ids: string[]) => void
  onChoose: (task: string, choice: SuggestionChoice) => void
  /** Run the action a row offers (`park_stale`). */
  onRowAct: (act: string) => void
}

/** One brief: only its headline folded; the facts line and one big button closed; every section with its own taps open. */
export function BriefCard(p: BriefCardProps) {
  const offered = offeredTasks(p.brief)
  const startAll = offered.slice(0, 3)
  const rows = p.brief.groups.flatMap((g) => g.rows)
  return (
    <section className={p.folded ? 'a-card hq-brief is-folded' : 'a-card hq-brief'} aria-label={t('brief_label')} data-testid="brief-card">
      <button type="button" className="hq-brief-fold" aria-expanded={!p.folded} title={t(p.folded ? 'brief_unfold' : 'brief_fold')} onClick={p.onFold} data-testid="brief-fold">
        {p.folded ? (
          <span className="hq-brief-line text-sm font-semibold">{p.brief.headline}</span>
        ) : (
          <span className="hq-brief-line text-xs a-muted">{t(SLOT_KEY[p.brief.slot])}</span>
        )}
        {p.folded ? <ChevronDown className="a-ic sm" aria-hidden="true" /> : <ChevronUp className="a-ic sm" aria-hidden="true" />}
      </button>
      {!p.folded && <p className="text-sm font-semibold">{p.brief.headline}</p>}
      {!p.folded && !p.open && (
        <ul className="hq-brief-facts" data-testid="brief-facts">
          {rows.slice(0, CLOSED_ROWS).map((r) => (
            <li key={r.key} className="text-xs">
              {r.text}
            </li>
          ))}
        </ul>
      )}
      {!p.folded && p.open && (
        <div data-testid="brief-open">
          {p.brief.groups.map((g) => (
            <div key={g.section} className="hq-brief-group">
              <p className="text-xs font-semibold">{sectionTitle(g.section)}</p>
              <ul>
                {g.rows.map((r) => (
                  <li key={r.key} className="hq-brief-row text-xs">
                    <span>{r.text}</span>
                    {r.act === 'park_stale' && (
                      <span className="hq-brief-row-actions">
                        <button type="button" className="a-btn compact" disabled={p.busy} onClick={() => p.onRowAct('park_stale')} data-testid="brief-park-all">
                          {t('brief_park_all')}
                        </button>
                      </span>
                    )}
                    {r.start && (
                      <span className="hq-brief-row-actions">
                        <button type="button" className="a-btn compact" disabled={p.busy} onClick={() => p.onStart([r.start as string])}>
                          {t('brief_start_row')}
                        </button>
                        <button type="button" className="a-btn secondary compact" disabled={p.busy} onClick={() => p.onChoose(r.start as string, 'defer')}>
                          {t('brief_tomorrow')}
                        </button>
                        <button
                          type="button"
                          className="a-btn secondary compact"
                          disabled={p.busy}
                          title={t('brief_not_this')}
                          aria-label={t('brief_not_this')}
                          onClick={() => p.onChoose(r.start as string, 'dismiss')}
                        >
                          <X className="a-ic sm" aria-hidden="true" />
                        </button>
                      </span>
                    )}
                  </li>
                ))}
              </ul>
              {g.more > 0 && <p className="text-xs a-muted">{tn('brief_more_rows', g.more)}</p>}
            </div>
          ))}
        </div>
      )}
      {p.error && (
        <p className="text-xs a-danger" role="alert">
          {p.error}
        </p>
      )}
      {!p.folded && (
        <div className="hq-brief-actions">
          {startAll.length > 0 ? (
            <button type="button" className="a-btn" disabled={p.busy} onClick={() => p.onStart(startAll)}>
              {tn('brief_start', startAll.length)}
            </button>
          ) : (
            <button type="button" className="a-btn" disabled={p.busy} onClick={p.onGotIt}>
              {t('brief_got_it')}
            </button>
          )}
          <button type="button" className="a-btn secondary" onClick={p.onToggle} aria-expanded={p.open}>
            {p.open ? t('brief_hide_details') : t('brief_details')}
          </button>
          {p.open && (
            <>
              {startAll.length > 0 && (
                <button type="button" className="a-btn secondary" disabled={p.busy} onClick={p.onGotIt}>
                  {t('brief_got_it')}
                </button>
              )}
              <button type="button" className="a-btn secondary" disabled={p.busy} onClick={p.onSnooze}>
                {t('brief_snooze')}
              </button>
            </>
          )}
          {/* Always on the card, open or closed: not wanting to start anything is a normal answer. */}
          <button type="button" className="a-btn secondary" disabled={p.busy} onClick={p.onSkip} data-testid="brief-skip">
            {t('brief_skip')}
          </button>
        </div>
      )}
    </section>
  )
}

/** The line that replaces a card after a tap: what happened, and one Undo while it can still be undone. */
export function BriefReceipt({ receipt, onUndo }: { receipt: Receipt; onUndo: (() => void) | null }) {
  return (
    <p className="hq-brief-receipt text-xs" role="status" data-testid="brief-receipt">
      <span>{t(RECEIPT_KEY[receipt])}</span>
      {onUndo && (
        <button type="button" className="a-btn secondary compact" onClick={onUndo}>
          {t('brief_undo')}
        </button>
      )}
    </p>
  )
}

/**
 * The slot above the box while a brief is live. When there is none, and nothing was just tapped,
 * it draws `fallback` (the Now strip), so the two never fight for the slot. One small read every
 * couple of minutes: the server has already decided whether there is anything to say.
 */
export function BriefStrip({
  idle,
  onSend,
  fallback,
}: {
  idle: boolean
  onSend: (prompt: string) => void
  fallback: ReactNode
}) {
  const qc = useQueryClient()
  const { data } = useQuery({ queryKey: BRIEF_QUERY_KEY, queryFn: fetchBrief, enabled: idle, staleTime: REFRESH_MS, refetchInterval: REFRESH_MS, retry: false })
  const [open, setOpen] = useState(false)
  const [folded, setFolded] = useState(readBriefFolded)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [receipt, setReceipt] = useState<{ what: Receipt; id: string; undo: BriefAct | null } | null>(null)
  useRefreshOn(['briefs:change'], () => void qc.invalidateQueries({ queryKey: BRIEF_QUERY_KEY }))
  // The line says what happened and goes by itself; a brief that is still live comes back with the next read.
  useEffect(() => {
    if (!receipt) return
    const timer = setTimeout(() => setReceipt(null), RECEIPT_MS)
    return () => clearTimeout(timer)
  }, [receipt])
  if (!idle) return null
  const refresh = () => qc.invalidateQueries({ queryKey: BRIEF_QUERY_KEY })
  // A card HQ says is over was answered elsewhere or its day has ended: read again, and it goes.
  const failed = (err: unknown) => {
    setError(whyBriefFailed(err))
    if (err instanceof HqHttpError && (err.status === 404 || err.status === 409)) void refresh()
  }
  const run = async (what: Receipt, id: string, act: Step, undo: BriefAct | null) => {
    setBusy(true)
    setError(null)
    try {
      await act()
      setReceipt({ what, id, undo })
      setOpen(false)
      await refresh()
    } catch (err) {
      console.warn('BriefStrip: the tap did not go through', err)
      failed(err)
    } finally {
      setBusy(false)
    }
  }
  if (receipt) {
    return (
      <BriefReceipt
        receipt={receipt.what}
        onUndo={
          receipt.undo
            ? () => {
                const id = receipt.id
                setReceipt(null)
                void actOnBrief(id, 'undo').then(refresh, () => setError(t('brief_failed')))
              }
            : null
        }
      />
    )
  }
  const brief = data ?? null
  if (!brief) return <>{fallback}</>
  const act = (what: Receipt, a: BriefAct) => run(what, brief.id, () => actOnBrief(brief.id, a), 'ack' === a || 'snooze' === a || 'skip' === a ? a : null)
  return (
    <BriefCard
      brief={brief}
      open={open}
      folded={folded}
      busy={busy}
      error={error}
      onToggle={() => setOpen((o) => !o)}
      onFold={() => {
        writeBriefFolded(!folded)
        setFolded(!folded)
      }}
      onGotIt={() => void act('acked', 'ack')}
      onSnooze={() => void act('snoozed', 'snooze')}
      onSkip={() => void act('skipped', 'skip')}
      onStart={(ids) =>
        void (async () => {
          setBusy(true)
          setError(null)
          try {
            const answer = await kickoffBrief(brief.id, ids)
            if (!answer.ok) {
              setError(answer.refused)
              return
            }
            setReceipt({ what: 'started', id: brief.id, undo: null })
            onSend(answer.prompt)
            await refresh()
          } catch (err) {
            console.warn('BriefStrip: the start did not go through', err)
            failed(err)
          } finally {
            setBusy(false)
          }
        })()
      }
      onRowAct={(a) => {
        if (a === 'park_stale') void run('parked', brief.id, () => parkStale(brief.id).then(() => undefined), null)
      }}
      onChoose={(task, choice) =>
        void run(choice === 'defer' ? 'tomorrow' : 'dismissed', brief.id, () => chooseForSuggestion(brief.id, task, choice), null)
      }
    />
  )
}
