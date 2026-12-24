import { useState } from 'react'
import { GitBranch } from 'lucide-react'
import { t, tn } from '~/strings'
import type { CardItem, GroupItem, HeaderItem, MarkerItem, TopicRef } from '~/lib/topicsApi'
import type { NonMessageItem } from '~/lib/topicsFeed'
import { dayLabel, dayPart, stretchLine } from '~/lib/topicWords'
import { Sheet } from '../ui/Sheet'
import type { OpenTopicOptions } from './TopicsContext'
import { longDay } from '~/lib/time'
import { standsLine } from '~/lib/topicStands'

interface Open {
  onOpen: (topic: TopicRef, options?: OpenTopicOptions) => void
}

/** A folded topic at the place its work happened: name, where it stands, when, and how many messages it holds. One button. */
export function TopicCard({ item, onOpen }: { item: CardItem } & Open) {
  const state = item.needsOwner ? t('topic_state_needs_you') : item.running ? t('topic_state_running') : t('topic_state_quiet')
  const when = stretchLine(item.firstAt, item.lastActivityAt, item.count)
  const line = standsLine(item.line)
  // Read aloud as its own sentence, not run into the time after it.
  const said = line && !/[.!?…]$/.test(line) ? `${line}.` : line
  return (
    <button
      type="button"
      className={`hq-tcard${item.needsOwner ? ' is-warn' : ''}`}
      aria-label={t('topic_card_label', { name: item.topic.name, state, line: said, when })}
      data-topic-card={item.topic.id}
      data-at={Date.parse(item.lastActivityAt) || undefined}
      onClick={() => onOpen(item.topic, { messageId: item.firstMessageId || undefined })}
    >
      <span className="hq-tcard-head">
        <GitBranch className="a-ic xs" aria-hidden="true" />
        <b className="a-body-sm-b hq-tcard-name">{item.topic.name}</b>
        {/* Colour is never the only signal: the state is also words. */}
        {item.needsOwner && (
          <span className="a-cap hq-tcard-state is-warn">
            <span className="a-dot warn" aria-hidden="true" />
            {t('topic_needs_you')}
          </span>
        )}
        {!item.needsOwner && item.running && (
          <span className="a-cap hq-tcard-state">
            <span className="a-spin" aria-hidden="true" />
            {t('topic_running')}
          </span>
        )}
      </span>
      {line && <span className="a-body-sm hq-tcard-line">{line}</span>}
      <span className="a-cap a-muted">{when}</span>
    </button>
  )
}

/** An earlier folded stretch of a topic: one small line at its own time. */
export function TopicMarker({ item, onOpen }: { item: MarkerItem } & Open) {
  const messages = tn('topic_messages', item.count)
  return (
    <button
      type="button"
      className="hq-tmark"
      aria-label={t('topic_marker_label', { name: item.topic.name, messages })}
      onClick={() => onOpen(item.topic, { messageId: item.firstMessageId || undefined })}
    >
      <GitBranch className="a-ic xs" aria-hidden="true" />
      <span className="a-cap">{t('topic_marker_line', { name: item.topic.name, messages })}</span>
    </button>
  )
}

/** Quiet neighbouring cards folded into one row: "5 topics", with the newest names. A tap lists the ones the row names. */
export function TopicGroupRow({ item, onOpen }: { item: GroupItem } & Open) {
  const [open, setOpen] = useState(false)
  const names = item.topics.map((x) => x.name).join(', ')
  const extra = item.count - item.topics.length
  const shown = extra > 0 ? tn('topic_group_more', extra, { names }) : names
  const when = dayPart(item.lastAt)
  const title = tn('topic_group_title', item.count)
  return (
    <>
      <button type="button" className="hq-tgroup" aria-label={t('topic_group_label', { title, names: shown, when })} aria-haspopup="dialog" onClick={() => setOpen(true)}>
        <span className="hq-tgroup-main">
          <b className="a-body-sm-b">{title}</b>
          <span className="a-body-sm a-muted hq-tgroup-names">{shown}</span>
        </span>
        <span className="a-cap a-muted">{when}</span>
      </button>
      {open && (
        <Sheet title={title} placement="bottom" onClose={() => setOpen(false)}>
          <div className="hq-topic-picker">
            {item.topics.map((topic) => (
              <button
                key={topic.id}
                type="button"
                className="a-row"
                onClick={() => {
                  setOpen(false)
                  onOpen(topic)
                }}
              >
                <GitBranch className="a-ic sm" aria-hidden="true" />
                <span className="a-row-main">
                  <b>{topic.name}</b>
                  <span className="a-cap a-muted">#{topic.tag}</span>
                </span>
              </button>
            ))}
            {extra > 0 && <p className="a-cap a-muted">{t('topic_group_sheet_note')}</p>}
          </div>
        </Sheet>
      )}
    </>
  )
}

/** Above each stretch of a settled topic, so its messages read under their #tag. */
export function TagHeader({ item, onOpen }: { item: HeaderItem } & Open) {
  const date = longDay(item.at)
  return (
    <div className="hq-tagrow" data-at={Date.parse(item.at) || undefined}>
      <button
        type="button"
        className="hq-tag"
        aria-label={t('topic_tag_header_label', { tag: item.topic.tag, date })}
        onClick={() => onOpen(item.topic)}
      >
        #{item.topic.tag}
      </button>
      <span className="a-cap a-muted">{t('topic_tag_header_line', { date })}</span>
    </div>
  )
}

/** "Earlier today", "Yesterday", "Monday": above the first card of a day. */
export function DayLabel({ at }: { at: string }) {
  return <span className="a-cap a-muted hq-daylabel">{dayLabel(at)}</span>
}


/** Draws one topic item of the list by its kind. */
export function TopicItemRow({ item, onOpen }: { item: NonMessageItem } & Open) {
  switch (item.kind) {
    case 'card':
      return <TopicCard item={item} onOpen={onOpen} />
    case 'marker':
      return <TopicMarker item={item} onOpen={onOpen} />
    case 'tag_header':
      return <TagHeader item={item} onOpen={onOpen} />
    case 'group':
      return <TopicGroupRow item={item} onOpen={onOpen} />
  }
}

/** The keyed row for one topic item, so the list can place it by its stable id. */
export const topicRow = (item: NonMessageItem, onOpen: Open['onOpen']) => <TopicItemRow key={item.itemId} item={item} onOpen={onOpen} />
