import { t } from '~/strings'
import type { AwayView } from '~/lib/awayCard'

interface Props {
  view: AwayView
  onSeeAll: () => void
  onClear: () => void
}

const time = (at: number) => new Date(at).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' })

/** What happened while the person was away: three rows, "and N more", and the way to the whole list in Activity. */
export function AwayCard({ view, onSeeAll, onClear }: Props) {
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
      <ul className="hq-away-rows">
        {view.rows.map((row) => (
          <li key={row.id} className="hq-away-row">
            <span className="a-dot ok" aria-hidden="true" />
            <span className="hq-away-title">{row.title}</span>
          </li>
        ))}
      </ul>
      <div className="hq-away-foot">
        <span className="a-muted">{view.more > 0 ? t('activity_away_more', { n: view.more }) : ''}</span>
        <button type="button" className="a-link" onClick={onSeeAll}>
          {t('activity_away_see_all')}
        </button>
      </div>
    </section>
  )
}
