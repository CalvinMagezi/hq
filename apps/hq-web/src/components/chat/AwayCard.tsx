import { useState } from 'react'
import { t } from '~/strings'
import { foldLine, type AwayCardView } from '~/lib/awayCard'
import { undoFolds } from '~/lib/topicActions'

interface Props {
  view: AwayCardView
  onSeeAll: () => void
  onClear: () => void
  /** The folds of this return were put back: refetch what is drawn. */
  onFoldsUndone?: () => void
}

const time = (at: number) => new Date(at).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' })

/** What happened while the person was away: three rows, "and N more", and the way to the whole list in Activity. */
export function AwayCard({ view, onSeeAll, onClear, onFoldsUndone }: Props) {
  const [busy, setBusy] = useState(false)
  const folds = view.folds
  const undo = async () => {
    if (!folds || busy) return
    setBusy(true)
    const done = await undoFolds(folds.undoEvents)
    setBusy(false)
    if (done) onFoldsUndone?.()
  }
  return (
    <section className="hq-away" aria-label={t('away_card_title')}>
      <div className="hq-away-head">
        <b>{t('away_card_title')}</b>
        <span className="a-cap a-muted">{t('activity_away_since', { time: time(view.since) })}</span>
        <span className="hq-away-gap" />
        <button type="button" className="a-link" onClick={onClear}>
          {t('activity_away_clear')}
        </button>
      </div>
      {folds && (
        <p className="hq-away-fold">
          <span>{foldLine(folds)}</span>
          {folds.undoable && (
            <button type="button" className="a-link" disabled={busy} onClick={() => void undo()}>
              {t('undo')}
            </button>
          )}
        </p>
      )}
      {view.rows.length > 0 && (
      <ul className="hq-away-rows">
        {view.rows.map((row) => (
          <li key={row.id} className="hq-away-row">
            <span className="a-dot ok" aria-hidden="true" />
            <span className="hq-away-title">{row.title}</span>
          </li>
        ))}
      </ul>
      )}
      {view.rows.length > 0 && (
      <div className="hq-away-foot">
        <span className="a-muted">{view.more > 0 ? t('activity_away_more', { n: view.more }) : ''}</span>
        <button type="button" className="a-link" onClick={onSeeAll}>
          {t('activity_away_see_all')}
        </button>
      </div>
      )}
    </section>
  )
}
