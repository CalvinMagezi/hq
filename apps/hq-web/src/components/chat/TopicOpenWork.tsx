import { t, tn } from '~/strings'
import type { TopicDetail } from '~/lib/topicsApi'

/** How many tasks the box names before it only counts the rest. */
const SHOWN = 3

/**
 * "Still open", at the top of a topic: each stuck or unreviewed task with why it is still there, the owner's first. A tap
 * asks HQ about it, naming the task by its id only, so a title someone else wrote is never sent as the owner's words.
 */
export function TopicOpenWork({ tasks, onSay }: { tasks: TopicDetail['tasks']; onSay: (text: string) => void }) {
  const left = tasks.filter((x) => x.status === 'blocked' || x.status === 'ready_for_review')
  if (left.length === 0) return null
  const rest = left.length - SHOWN
  return (
    <div className="hq-topic-open">
      <span className="a-grp">{t('topic_open_title')}</span>
      {left.slice(0, SHOWN).map((task) => {
        const review = task.status === 'ready_for_review'
        const waiting = task.waitingOn && task.waitingOn.toLowerCase() !== 'owner' ? task.waitingOn : undefined
        const why = task.needsOwner
          ? t('topic_open_yours')
          : review
            ? t('topic_open_review')
            : waiting
              ? t('topic_open_blocked_on', { what: waiting })
              : t('topic_open_blocked')
        return (
          <button key={task.id} type="button" onClick={() => onSay(t(review ? 'topic_open_ask_review' : 'topic_open_ask_blocked', { id: task.displayId }))}>
            <b className="a-body-sm-b">{task.title}</b>
            <span className={task.needsOwner ? 'a-cap a-warn-t' : 'a-cap a-muted'}>{why}</span>
          </button>
        )
      })}
      {rest > 0 && <span className="a-cap a-muted">{tn('topic_open_rest', rest)}</span>}
    </div>
  )
}
