import { t } from '~/strings'

/** Ready messages over a topic's box: a tap sends exactly the words on it. */
export function TopicStarters({ items, onSay }: { items: string[]; onSay: (text: string) => void }) {
  if (items.length === 0) return null
  return (
    <div className="hq-topic-starters" role="group" aria-label={t('topic_starters_label')}>
      {items.map((text) => (
        <button key={text} type="button" className="a-btn secondary compact" onClick={() => onSay(text)}>
          {text}
        </button>
      ))}
    </div>
  )
}
