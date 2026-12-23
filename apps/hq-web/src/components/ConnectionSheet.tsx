import { useEffect, useState } from 'react'
import type { UseConnectionResult } from '~/lib/connection'
import { clockTime, relTime } from '~/lib/time'
import { t } from '~/strings'
import { Sheet } from '~/components/ui/Sheet'

export interface ConnectionSheetProps {
  onClose: () => void
  connection: UseConnectionResult
}

function formatLastAnswer(timestamp: number | null): string {
  if (timestamp === null) return t('sheet_never')
  const timeStr = clockTime(timestamp)
  const ago = relTime(timestamp)
  return ago ? `${timeStr}, ${ago}` : timeStr
}

export function ConnectionSheet({ onClose, connection }: ConnectionSheetProps) {
  const [now, setNow] = useState(() => Date.now())

  useEffect(() => {
    const id = window.setInterval(() => setNow(Date.now()), 1000)
    return () => window.clearInterval(id)
  }, [])

  const address = typeof window !== 'undefined' ? window.location.host : 'hq.example.ts.net'
  const lastAnswerText = formatLastAnswer(connection.lastHelloAnsweredAt)
  const remainingSeconds = connection.nextTryMs !== null
    ? Math.max(0, Math.ceil((connection.nextTryMs - now) / 1000))
    : 20
  const countdownText = t('sheet_seconds_remaining', { seconds: remainingSeconds })

  return (
    <Sheet title={connection.words} placement="side" onClose={onClose}>
      {connection.state === 'unreachable' && (
        <>
          <p className="a-body-sm a-muted">
            {t('sheet_unreachable_body', { address })}
          </p>
          <div>
            <div className="a-drow" style={{ padding: 0 }}>
              <span>{t('sheet_last_answer')}</span>
              <span>{lastAnswerText}</span>
            </div>
            <div className="a-drow" style={{ padding: 0 }}>
              <span>{t('sheet_trying_again')}</span>
              <span>{countdownText}</span>
            </div>
            <div className="a-drow" style={{ padding: 0 }}>
              <span>{t('sheet_this_browser')}</span>
              <span>{connection.online ? t('sheet_online') : t('sheet_offline')}</span>
            </div>
          </div>
          <p className="a-body-sm">{t('sheet_saved_copy_line')}</p>
          <button className="a-btn block" type="button" onClick={connection.tryNow}>
            {t('sheet_try_again_now')}
          </button>
          <details className="cs-checks">
            <summary className="a-btn quiet block">{t('sheet_what_else_check')}</summary>
            <ul className="a-body-sm">
              <li>{t('sheet_check_computer')}</li>
              <li>{t('sheet_check_network')}</li>
              <li>{t('sheet_check_other')}</li>
            </ul>
          </details>
        </>
      )}

      {connection.state === 'starting' && (
        <>
          <p className="a-body-sm a-muted">{t('sheet_starting_body')}</p>
          {connection.hello?.starting && (
            <p className="a-body-sm">
              {t('sheet_starting_step', {
                step: connection.hello.starting.step,
                steps: connection.hello.starting.steps,
                step_name: connection.hello.starting.step_name,
              })}
            </p>
          )}
        </>
      )}

      {connection.state === 'connected' && (
        <>
          <p className="a-body-sm a-muted">{t('sheet_connected_body')}</p>
          <div className="a-drow" style={{ padding: 0 }}>
            <span>{t('sheet_address_label')}</span>
            <span>{address}</span>
          </div>
        </>
      )}

      {connection.state === 'offline' && (
        <p className="a-body-sm a-muted">{t('fail_send_message_offline')}</p>
      )}

      {connection.state === 'signed_out' && (
        <p className="a-body-sm a-muted">{t('reason_signed_out')}</p>
      )}

      {connection.state === 'reconnecting' && (
        <p className="a-body-sm a-muted">{t('state_reconnecting')}</p>
      )}

      {connection.state === 'ai_down' && (
        <p className="a-body-sm a-muted">{t('fail_finish_reply_ai_down')}</p>
      )}
    </Sheet>
  )
}
