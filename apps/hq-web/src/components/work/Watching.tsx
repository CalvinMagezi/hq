import { useState } from 'react'
import { t } from '~/strings'
import { useStopWatched, watchedAbout, watchedWhen, type Watched } from '~/lib/watchingApi'

/** What HQ is watching and running by itself, each with the way to end it. */
export function Watching({ items }: { items: Watched[] }) {
  if (items.length === 0) return null
  return (
    <section className="hq-atwork-watching" aria-labelledby="hq-atwork-watching">
      <h2 id="hq-atwork-watching" className="a-body-sm-b">{t('work_watching')}</h2>
      <ul className="hq-atwork-list">
        {items.map((item) => (
          <WatchedRow key={`${item.source}:${item.id}`} item={item} />
        ))}
      </ul>
    </section>
  )
}

function WatchedRow({ item }: { item: Watched }) {
  const stop = useStopWatched()
  const [sure, setSure] = useState(false)
  const [failed, setFailed] = useState(false)
  // A routine is paused, so the chat can bring it back.
  const pauses = item.source === 'routine'
  const press = async () => {
    if (!sure) return setSure(true)
    setSure(false)
    setFailed(!(await stop(item)))
  }
  return (
    <li className="a-card hq-atwork-watch">
      <b className="a-body-sm-b hq-atwork-title">{item.title}</b>
      <span className="a-body-sm hq-atwork-title">{watchedAbout(item)}</span>
      {item.problem && <span className="a-cap a-warn-t">{item.problem}</span>}
      <span className="a-cap a-muted">{watchedWhen(item)}</span>
      {failed && <span className="a-cap a-warn-t" role="alert">{t('work_watch_stop_failed')}</span>}
      <button type="button" className="a-link hq-atwork-stop" onClick={() => void press()} onBlur={() => setSure(false)}>
        {sure ? t(pauses ? 'work_watch_pause_sure' : 'work_watch_stop_sure') : t(pauses ? 'work_watch_pause' : 'work_watch_stop')}
      </button>
    </li>
  )
}
