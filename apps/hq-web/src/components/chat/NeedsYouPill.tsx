import { tn } from '~/strings'

interface Props {
  /** How many requests wait for the person. */
  count: number
  /** The pane is already showing them. */
  open: boolean
  onOpen: () => void
}

/**
 * The way to the requests from the chat head, now that the bar has no Inbox. It says how many wait; on a narrow
 * screen only the number shows and the full words stay in the label.
 */
export function NeedsYouPill({ count, open, onOpen }: Props) {
  const line = tn('chat_needs_pill', count)
  const words = line.replace(String(count), '').trim()
  return (
    <button type="button" className="hq-need-pill" aria-label={line} aria-pressed={open} onClick={onOpen}>
      <b>{count}</b>{' '}
      {words && <span className="hq-need-words">{words}</span>}
    </button>
  )
}
