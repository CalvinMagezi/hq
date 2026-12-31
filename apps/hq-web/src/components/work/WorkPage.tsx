import { useRef } from 'react'
import { Link, useNavigate } from '@tanstack/react-router'
import { ArrowRight, ChevronRight } from 'lucide-react'
import { t, tn } from '~/strings'
import { useHQStore } from '~/store/hqStore'
import { useWS } from '~/context/WebSocketContext'
import { useSharedConnection } from '~/lib/connection'
import type { StreamMark } from '~/lib/streams'
import { OWN_AGENT } from '~/lib/names'
import { useWork, workDoing, workTitle, workWho, type WorkItem } from '~/lib/workApi'
import { Panes } from '../ui/Panes'
import { StreamPane } from '../chat/StreamPane'
import { JobNow } from './JobNow'
import { Watching } from './Watching'
import { useWatching } from '~/lib/watchingApi'
import { useChatOutbox } from '../chat/useChatOutbox'
import './work.css'

/**
 * The Work place: what is running beside the main chat, one row each, with the open job beside the list. Running things
 * only: a finished job's answer is in the chat, and nothing here is a backlog. The topics are one row under the list.
 */
export function WorkPage({ job }: { job?: string }) {
  const navigate = useNavigate()
  const { data: items, isError } = useWork(true)
  const newAnswers = useHQStore((s) => s.topicsUnread)
  // An HQ without this list says nothing about it.
  const { data: watched = [] } = useWatching()
  // A job that ends leaves the list while its chat is still being read: its name is kept.
  const names = useRef(new Map<string, string>())
  for (const item of items ?? []) if (item.kind === 'job') names.current.set(item.id, item.title)
  const open = job ? items?.find((x) => x.kind === 'job' && x.id === job) : undefined
  const mark: StreamMark | null = job
    ? { threadId: job, title: names.current.get(job) ?? t('stream_head'), status: open ? (open.waiting ? 'waiting' : 'running') : 'done' }
    : null
  const close = () => void navigate({ to: '/work', search: {} })

  const list = (
    <div className="hq-atwork">
      {isError && <p className="a-body-sm a-muted" role="alert">{t('work_failed')}</p>}
      {!items && !isError && <span role="status" className="a-skel t" aria-label={t('web_loading')} />}
      {items && items.length === 0 && watched.length === 0 ? (
        <div className="hq-atwork-none">
          <b className="a-body">{t('work_none_title')}</b>
          <p className="a-body-sm a-muted">{t('work_none_body')}</p>
        </div>
      ) : (
        <ul className="hq-atwork-list">
          {(items ?? []).map((item) => (
            <WorkRow key={`${item.kind}:${item.id}`} item={item} current={item.id === job} />
          ))}
        </ul>
      )}
      <Watching items={watched} />
      <Link to="/topics" search={{}} className="hq-atwork-topics">
        <span>
          <b className="a-body-sm-b">{t('place_topics')}</b>
          {newAnswers > 0 ? <span className="a-cap a-ok-t">{tn('work_topics_new', newAnswers)}</span> : <span className="a-cap a-muted">{t('work_topics_sub')}</span>}
        </span>
        <ChevronRight className="a-ic sm" aria-hidden="true" />
      </Link>
    </div>
  )

  return (
    <Panes
      list={list}
      listLabel={t('place_work')}
      detail={mark ? <OpenJob key={mark.threadId} mark={mark} item={open} onClose={close} /> : <PickJob none={items?.length === 0} />}
      detailLabel={mark?.title ?? t('place_work')}
      showDetail={!!job}
      className="hq-topics-panes"
      resizeKey="work"
    />
  )
}

// With no job at all there is nothing to pick, so nothing asks for it.
function PickJob({ none }: { none: boolean }) {
  return none ? null : <p className="hq-topics-pick a-body-sm a-muted">{t('work_pick')}</p>
}

// A spinner only while something is running: a dot when it waits for the owner, nothing when it is idle.
function mark(item: WorkItem) {
  if (item.waiting) return <span className="hq-atwork-dot" aria-hidden="true" />
  if (item.idle) return null
  return <span className="a-spin" aria-hidden="true" />
}

function WorkRow({ item, current }: { item: WorkItem; current: boolean }) {
  const body = (
    <>
      <b className="a-body-sm-b hq-atwork-title">{workTitle(item)}</b>
      <span className={item.waiting ? 'hq-atwork-doing a-warn-t' : 'hq-atwork-doing'}>
        {mark(item)}
        {workDoing(item)}
      </span>
      <span className="a-cap a-muted">{workWho(item)}</span>
    </>
  )
  return (
    <li className="a-card hq-atwork-row" aria-current={current || undefined}>
      {item.kind === 'job' ? (
        <Link to="/work" search={{ job: item.id }} className="hq-atwork-open">
          {body}
        </Link>
      ) : item.agent === OWN_AGENT ? (
        // It has no session of its own: the reply that asked for it shows its steps.
        <Link to="/chat" className="hq-atwork-open">
          {body}
        </Link>
      ) : (
        <Link to="/helpers/$id" params={{ id: item.id }} className="hq-atwork-open">
          {body}
        </Link>
      )}
      {item.waiting && (
        <Link to="/inbox" className="a-link hq-atwork-answer">
          {t('work_answer_inbox')}
          <ArrowRight className="a-ic xs" aria-hidden="true" />
        </Link>
      )}
    </li>
  )
}

/** The open job, with what its chat needs from the connection. */
function OpenJob({ mark, item, onClose }: { mark: StreamMark; item?: WorkItem; onClose: () => void }) {
  const { send, connected } = useWS()
  const connState = useSharedConnection()
  const outbox = useChatOutbox(null)
  return <StreamPane stream={mark} connected={connected} connState={connState} send={send} outbox={outbox} onClose={onClose} backLabel={t('work_back')} live={item && !item.waiting ? <JobNow item={item} /> : undefined} />
}
