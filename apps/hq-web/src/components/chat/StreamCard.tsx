import { ArrowRight, Check, CircleAlert, Square, TriangleAlert } from 'lucide-react'
import { useWS } from '~/context/WebSocketContext'
import { t, tn } from '~/strings'
import { stopReply } from '~/lib/chatConnection'
import { liveText } from '~/lib/stepText'
import { useStreamView, type StreamMark, type StreamStatus } from '~/lib/streams'
import { threadApi } from '~/lib/threadApi'
import { toastNotice } from '~/lib/toast'
import { useLiveSteps } from '~/store/threadStore'

const WORDS = {
  running: 'stream_working',
  waiting: 'stream_waiting',
  done: 'stream_done',
  failed: 'stream_failed',
  stopped: 'stream_stopped',
} as const satisfies Record<StreamStatus, string>

/** The mark in front of a job's state; a running one spins instead. */
const ICONS = {
  waiting: { Icon: CircleAlert, tone: ' a-warn-t' },
  done: { Icon: Check, tone: '' },
  failed: { Icon: TriangleAlert, tone: ' a-warn-t' },
  stopped: { Icon: Square, tone: '' },
} as const

function StateIcon({ status }: { status: StreamStatus }) {
  const shown = status === 'running' ? null : ICONS[status]
  return shown ? <shown.Icon className={`a-ic xs${shown.tone}`} aria-hidden="true" /> : <span className="a-spin" aria-hidden="true" />
}

/** Under the message that started a job beside the chat: where it has got to, a way in, and a stop. */
export function StreamCard({ mark }: { mark: StreamMark }) {
  const running = mark.status === 'running'
  const steps = useLiveSteps(running ? mark.threadId : null)
  const open = useStreamView((s) => s.open)
  const { send } = useWS()
  const last = steps?.[steps.length - 1]
  const detail = running && last ? (last.words ? liveText(last.words) : tn('stream_steps', steps?.length ?? 0)) : null
  const stop = () =>
    void stopReply(mark.threadId, send, threadApi.stopThread).then((ok) => {
      if (!ok) toastNotice(t('stream_stop_failed'))
    })
  return (
    <div className="hq-stream-card" data-status={mark.status}>
      <StateIcon status={mark.status} />
      <span className="hq-stream-state" role="status">
        {t(WORDS[mark.status])}
        {detail && <span className="a-muted">{` · ${detail}`}</span>}
      </span>
      {running && (
        <button type="button" className="a-btn quiet compact" onClick={stop}>
          {t('chat_stop')}
        </button>
      )}
      <button type="button" className="a-btn quiet compact" onClick={() => open(mark)} aria-label={t('stream_open_named', { name: mark.title })}>
        {t('stream_open')}
        <ArrowRight className="a-ic xs" aria-hidden="true" />
      </button>
    </div>
  )
}

/** Over the answer that came back: which job it is from, and the way to how it was done. */
export function StreamFrom({ mark }: { mark: StreamMark }) {
  const open = useStreamView((s) => s.open)
  return (
    <button type="button" className="hq-stream-from a-link" onClick={() => open(mark)}>
      {t('stream_from', { name: mark.title })}
    </button>
  )
}
