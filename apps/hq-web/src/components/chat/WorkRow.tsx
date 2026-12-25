import { ChevronDown, CheckCircle2 } from 'lucide-react'
import { t, tn } from '~/strings'
import type { ThreadMessage } from '~/store/threadStore'
import { latestLine, updateCount } from '~/lib/workRows'
import { usePersistentToggle } from './usePersistentToggle'
import { IdText } from './IdChip'
import { clockTime } from '~/lib/time'

interface Props {
  /** Stable for the row's life: the key of its first message. */
  id: string
  messages: ThreadMessage[]
  /** The helper's name when HQ knows it. */
  name?: string
  /** Whether the helper is working now; nothing is drawn as running that HQ cannot tell is. */
  running: boolean
}

/**
 * One row for everything a helper posted in a stretch: a spinner while it works, its latest line and how many updates
 * there were. A tap lists the updates; it never opens by itself, and opening it does not move the reader.
 */
export function WorkRow({ id, messages, name, running }: Props) {
  const [open, setOpen] = usePersistentToggle(`workrow:${id}`, false)
  const title = name ? t('work_row_title', { name }) : t('work_row_title_plain')
  const state = running ? t('work_row_running') : t('work_row_finished')
  const n = updateCount(messages)
  const line = latestLine(messages)
  const latest = messages[messages.length - 1]
  const sub = line ? tn('work_row_sub', n, { line }) : tn('work_row_sub', n, { line: state })
  return (
    <div className="hq-work" data-running={running || undefined}>
      <button
        type="button"
        className="hq-work-head"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        {running ? <span className="a-spin" aria-hidden="true" /> : <CheckCircle2 className="a-ic sm hq-work-done" aria-hidden="true" />}
        <span className="hq-work-main">
          <b className="a-body-sm hq-work-title">{title}</b>
          <span className="a-body-sm a-muted hq-work-sub">
            <span className="a-sr">{state}. </span>
            {sub}
          </span>
        </span>
        {latest && <span className="a-cap a-muted hq-work-at">{clockTime(latest.createdAt)}</span>}
        <ChevronDown className={`a-ic sm hq-work-chev${open ? ' is-open' : ''}`} aria-hidden="true" />
      </button>
      {open && (
        <ul className="hq-work-lines">
          {messages.map((m) => (
            <li key={m.messageId} className="hq-work-line">
              <span className="a-cap a-muted hq-work-time">{clockTime(m.createdAt)}</span>
              <span className="a-body-sm hq-work-text">
                <IdText text={m.content} />
              </span>
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}
