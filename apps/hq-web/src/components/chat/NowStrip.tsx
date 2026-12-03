import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Check, X } from 'lucide-react'
import { t } from '~/strings'
import { NOW_MATTER_KIND, NOW_QUERY_KEY, answerNow, fetchNow, type NowAnswer, type NowSuggestion } from '~/lib/nowApi'

const STALE_MS = 5 * 60 * 1000

/** What HQ says while the chat is idle: pills for what is due, what waits on you, what an older chat left open. */
export function NowLine({
  items,
  onPick,
  onAnswer,
}: {
  items: NowSuggestion[]
  onPick: (s: NowSuggestion) => void
  onAnswer: (s: NowSuggestion, answer: NowAnswer) => void
}) {
  if (items.length === 0) return null
  return (
    <div className="hq-now" role="group" aria-label={t('chat_now_label')}>
      {items.map((s) => (
        <span key={s.key} className="hq-now-item">
          <button type="button" className="a-btn secondary compact" title={s.why} onClick={() => onPick(s)}>
            {s.label}
          </button>
          {s.kind === NOW_MATTER_KIND && (
            <button type="button" className="a-ib sm" aria-label={t('chat_now_done')} title={t('chat_now_done')} onClick={() => onAnswer(s, 'done')}>
              <Check className="a-ic sm" aria-hidden="true" />
            </button>
          )}
          <button type="button" className="a-ib sm" aria-label={t('chat_now_dismiss')} title={t('chat_now_dismiss')} onClick={() => onAnswer(s, 'dismissed')}>
            <X className="a-ic sm" aria-hidden="true" />
          </button>
        </span>
      ))}
    </div>
  )
}

/**
 * The slot above the box when nothing else wants it and the person is not typing. One read per
 * five minutes, on opening and on coming back to the tab. A tap sends the request and a cross hides it
 * here and tells HQ, which keeps it away for a few days.
 */
export function NowStrip({ idle, onPick }: { idle: boolean; onPick: (prompt: string) => void }) {
  const { data } = useQuery({ queryKey: NOW_QUERY_KEY, queryFn: fetchNow, enabled: idle, staleTime: STALE_MS, retry: false })
  const [gone, setGone] = useState<ReadonlySet<string>>(new Set())
  if (!idle) return null
  const items = (data ?? []).filter((s) => !gone.has(s.key))
  const record = (s: NowSuggestion, answer: NowAnswer) => {
    setGone((g) => new Set(g).add(s.key))
    void answerNow(s, answer).catch((err) => console.warn('NowStrip: could not record the answer', err))
  }
  return (
    <NowLine
      items={items}
      onPick={(s) => {
        record(s, 'tapped')
        onPick(s.prompt)
      }}
      onAnswer={record}
    />
  )
}
