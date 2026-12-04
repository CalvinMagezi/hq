import { useState, type ReactNode } from 'react'
import { Check } from 'lucide-react'
import { t, tn } from '~/strings'
import type { ThreadMessage } from '~/store/threadStore'
import { inOrder } from '~/lib/topicPick'
import { firstName, foldedLine, movedLine, runAction } from '~/lib/topicActions'
import { topicsApi, type Target, type Topic } from '~/lib/topicsApi'
import { TopicPicker } from './TopicPicker'
import type { Picking } from './usePicking'

/**
 * A message while messages are being picked: the whole row is one checkbox, and what is inside it cannot be tapped.
 * A message that cannot be picked (off the record, or not saved yet) is dimmed and left alone.
 */
export function PickRow({ id, picking, pickable = true, children }: { id: string; picking: Picking; pickable?: boolean; children: ReactNode }) {
  if (!picking.active) return <>{children}</>
  if (!pickable) {
    return (
      <div className="hq-pick is-off" inert>
        {children}
      </div>
    )
  }
  const on = picking.ids.has(id)
  return (
    <div className={`hq-pick${on ? ' is-on' : ''}`}>
      <button type="button" role="checkbox" aria-checked={on} aria-label={t('topic_pick_message')} className="hq-pick-hit" onClick={() => picking.toggle(id)}>
        <span className="hq-pick-box" aria-hidden="true">
          {on && <Check className="a-ic xs" />}
        </span>
      </button>
      <div className="hq-pick-body" inert>
        {children}
      </div>
    </div>
  )
}

interface FoldProps {
  picking: Picking
  /** The messages on screen, in order, so the picked ones go to the server in the order they were said. */
  messages: ThreadMessage[]
  /** After a fold went through: refetch what is drawn. */
  onDone: () => void
}

/** The sheet that replaces the box while picking (T-Phone-Fold): which messages, which topic, Fold. */
export function FoldBar({ picking, messages, onDone }: FoldProps) {
  const [name, setName] = useState('')
  const [into, setInto] = useState<Topic | null>(null)
  const [choosing, setChoosing] = useState(false)
  const [busy, setBusy] = useState(false)
  const ids = inOrder(messages, picking.ids)
  const ready = ids.length > 0 && (into !== null || name.trim() !== '')

  const fold = async () => {
    if (!ready || busy) return
    setBusy(true)
    const to: Target = into ? { topic: { id: into.id } } : { new: { name: name.trim() } }
    const out = await runAction(() => topicsApi.fold(ids, to), (r) => foldedLine(ids.length, firstName(r, into?.name ?? name.trim())))
    setBusy(false)
    if (out.ok) {
      picking.cancel()
      onDone()
    }
  }

  return (
    <section className="hq-foldbar" aria-label={t('topic_fold_title_none')}>
      <div className="hq-foldbar-head">
        <b className="a-body-sm-b" aria-live="polite">
          {ids.length > 0 ? tn('topic_fold_title', ids.length) : t('topic_fold_title_none')}
        </b>
        <button type="button" className="a-link" onClick={picking.cancel}>
          {t('topic_fold_cancel')}
        </button>
      </div>
      <p className="a-cap a-muted">{t('topic_fold_help')}</p>
      <div className="hq-foldbar-row">
        <label className="a-field hq-foldbar-name">
          <span className="a-cap a-muted">{t('topic_fold_name_label')}</span>
          <input
            className="a-input"
            type="text"
            value={into ? into.name : name}
            readOnly={into !== null}
            maxLength={80}
            placeholder={t('topic_fold_name_placeholder')}
            onChange={(e) => setName(e.target.value)}
          />
        </label>
        <button type="button" className="a-btn secondary compact" onClick={() => (into ? setInto(null) : setChoosing(true))}>
          {into ? t('topic_fold_new') : t('topic_fold_add_existing')}
        </button>
      </div>
      <button type="button" className="a-btn primary hq-foldbar-go" disabled={!ready || busy} onClick={() => void fold()}>
        {t('topic_fold_do')}
      </button>
      {choosing && (
        <TopicPicker
          title={t('topic_pick_title')}
          onClose={() => setChoosing(false)}
          onPick={(topic) => {
            setInto(topic)
            setChoosing(false)
          }}
        />
      )}
    </section>
  )
}

interface MoveProps {
  topicId: string
  picking: Picking
  messages: ThreadMessage[]
  onDone: () => void
}

/** Moving messages out of a topic: to another topic, or out of every topic. Takes the place of the topic's box while picking. */
export function MoveBar({ topicId, picking, messages, onDone }: MoveProps) {
  const [choosing, setChoosing] = useState(false)
  const [busy, setBusy] = useState(false)
  const ids = inOrder(messages, picking.ids)

  const move = async (to: Target) => {
    if (ids.length === 0 || busy) return
    setBusy(true)
    const out = await runAction(() => topicsApi.move(topicId, ids, to), () => movedLine(ids.length))
    setBusy(false)
    if (out.ok) {
      picking.cancel()
      onDone()
    }
  }

  return (
    <section className="hq-foldbar" aria-label={t('topic_move_title_none')}>
      <div className="hq-foldbar-head">
        <b className="a-body-sm-b" aria-live="polite">
          {ids.length > 0 ? tn('topic_move_title', ids.length) : t('topic_move_title_none')}
        </b>
        <button type="button" className="a-link" onClick={picking.cancel}>
          {t('topic_fold_cancel')}
        </button>
      </div>
      <p className="a-cap a-muted">{t('topic_move_help')}</p>
      <div className="hq-foldbar-row">
        <button type="button" className="a-btn secondary compact" disabled={ids.length === 0 || busy} onClick={() => setChoosing(true)}>
          {t('topic_move_to_topic')}
        </button>
        <button type="button" className="a-btn primary compact" disabled={ids.length === 0 || busy} onClick={() => void move('loose')}>
          {t('topic_move_loose')}
        </button>
      </div>
      {choosing && (
        <TopicPicker
          title={t('topic_pick_title')}
          exclude={[topicId]}
          onClose={() => setChoosing(false)}
          onPick={(topic) => {
            setChoosing(false)
            void move({ topic: { id: topic.id } })
          }}
        />
      )}
    </section>
  )
}
