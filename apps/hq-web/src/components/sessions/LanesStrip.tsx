import { TriangleAlert } from 'lucide-react'
import { useMemo } from 'react'
import { t, tn } from '~/strings'
import { fetchLaneQuotas, laneRows, nextStep, type LaneRow } from '~/lib/lanes'
import type { HarnessSession } from '~/lib/sessionsApi'
import { usePolled } from './usePolled'

/** Allowances are sampled every 10 minutes on the server; once a minute here costs nothing and catches a refresh. */
const LANES_POLL_MS = 60_000

const TONE_CLASS: Record<LaneRow['tone'], string> = { ok: 'a-ok-t', warn: 'a-warn-t', danger: 'a-danger-t', unknown: 'a-muted' }

function Row({ row, picked, onPick }: { row: LaneRow; picked: boolean; onPick: () => void }) {
  const load = [row.needs > 0 ? tn('lanes_needs', row.needs) : null, row.running > 0 ? tn('lanes_running', row.running) : null].filter(Boolean).join(' · ')
  return (
    <li data-lane={row.lane} data-tone={row.tone}>
      <button type="button" className="lanes-row" aria-pressed={picked} aria-label={t('lanes_pick', { name: row.name })} onClick={onPick}>
      <span className="lanes-name">
        <b className="a-body-b">{row.name}</b>
        <span className={`a-cap ${row.needs > 0 ? 'a-warn-t' : 'a-muted'}`}>{load || t('lanes_idle')}</span>
      </span>
      <span className="lanes-fact">
        <span className={`a-body-sm ${TONE_CLASS[row.tone]}`}>{row.line}</span>
        {row.note && <span className="a-cap a-muted">{row.note}</span>}
      </span>
      </button>
    </li>
  )
}

interface Props {
  sessions: HarnessSession[]
  /** The lane the list is narrowed to, if any; tapping its row again, or the list's banner, takes the filter off. */
  picked: string | null
  onPick: (lane: string | null) => void
  /** The line's button: jump the list to the helpers that wait on the person. */
  onShowNeeds: () => void
}

/**
 * The top of the Helpers list when many coding agents run at once: which lane has allowance left, what runs on
 * each, and the one thing to do next. It reads the same `/api/lane-quotas` the CLI does, and never shows an unread
 * allowance as zero.
 */
export function LanesStrip({ sessions, picked, onPick, onShowNeeds }: Props) {
  const quotas = usePolled('lane-quotas', fetchLaneQuotas, LANES_POLL_MS)
  const { rows, quiet } = useMemo(() => laneRows(quotas.data, sessions), [quotas.data, sessions])
  const next = useMemo(() => nextStep(rows), [rows])
  if (quotas.loading && rows.length === 0) return null
  if (rows.length === 0 && quiet.length === 0 && !quotas.error) return null
  return (
    <section className="lanes" aria-label={t('lanes_aria')}>
      <p className="a-grp">{t('lanes_title')}</p>
      {quotas.error && !quotas.data && (
        <p className="a-stale lanes-note" role="status">
          <TriangleAlert className="a-ic" aria-hidden="true" />
          <span>{t('lanes_failed', { reason: quotas.error })}</span>
        </p>
      )}
      {quotas.data && !quotas.data.enabled && <p className="a-body-sm a-muted px-4">{t('lanes_off')}</p>}
      {rows.length > 0 && (
        <ul className="lanes-list">
          {rows.map((r) => (
            <Row key={r.lane} row={r} picked={picked === r.lane} onPick={() => onPick(picked === r.lane ? null : r.lane)} />
          ))}
        </ul>
      )}
      {quiet.length > 0 && <p className="a-cap a-muted px-4 pt-1">{t('lanes_quiet', { names: quiet.join(', ') })}</p>}
      {next && (
        <p className="lanes-next a-body-sm" role="status">
          {next.kind === 'needs' && (
            <>
              <span>{tn('lanes_next_needs', next.count)}</span>
              <button type="button" className="a-btn secondary compact" onClick={onShowNeeds}>
                {t('lanes_next_show')}
              </button>
            </>
          )}
          {next.kind === 'low' && <span>{t('lanes_next_low', { names: next.names.join(', ') })}</span>}
          {next.kind === 'clear' && <span className="a-muted">{t('lanes_next_clear')}</span>}
        </p>
      )}
    </section>
  )
}
