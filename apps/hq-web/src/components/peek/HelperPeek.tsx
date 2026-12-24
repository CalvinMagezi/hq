import { useState } from 'react'
import { Link } from '@tanstack/react-router'
import { useQuery } from '@tanstack/react-query'
import { Loader2 } from 'lucide-react'
import { Sheet } from '~/components/ui/Sheet'
import { BlockedCallout } from '~/components/sessions/BlockedCallout'
import { ActionError, StopButton, useAction } from '~/components/sessions/SessionActions'
import { HelperPill } from '~/components/sessions/SessionRow'
import { SessionSendBox } from '~/components/sessions/SessionSendBox'
import { SessionTerminal } from '~/components/sessions/SessionTerminal'
import { canSend, globalSessionsApi, isAway, isBlocked } from '~/lib/sessionsApi'
import { computerName, screenPollMs, sessionTitle } from '~/lib/workbench'
import { t } from '~/strings'
import { AwayNote } from '~/components/sessions/AwayNote'

const REFRESH_MS = 5_000

/** The helper without leaving the page: what it waits on or a box to steer it, the end of its screen, and Stop. */
export function HelperPeek({ id, onClose }: { id: string; onClose: () => void }) {
  const helper = useQuery({ queryKey: ['peek-helper', id], queryFn: () => globalSessionsApi.get(id), refetchInterval: REFRESH_MS, retry: false })
  const [sent, setSent] = useState(0)
  const [screen, setScreen] = useState('')
  const refresh = async () => {
    await helper.refetch()
  }
  const action = useAction(refresh)
  const afterSend = async () => {
    setSent((n) => n + 1)
    await refresh()
  }
  const s = helper.data
  const running = s?.status === 'running'
  return (
    <Sheet title={s ? sessionTitle(s) : t('peek_helper')} onClose={onClose} placement="side">
      {helper.isPending && <Loader2 className="a-ic animate-spin" aria-hidden="true" />}
      {!s && helper.isError && (
        <p role="alert" className="a-body-sm a-warn-t">
          {t('peek_unavailable')}
        </p>
      )}
      {s && (
        <>
          <p className="a-body-sm a-muted">
            <HelperPill session={s} /> {computerName(s.host)}
          </p>
          {isAway(s) && <AwayNote session={s} />}
          {running && canSend(s) && (isBlocked(s) ? <BlockedCallout session={s} screenText={screen} pendingGrant={null} onSent={afterSend} /> : <SessionSendBox session={s} onSent={afterSend} />)}
          <SessionTerminal sessionId={s.id} refreshKey={sent} active={running} pollMs={screenPollMs(s)} onText={setScreen} helper={sessionTitle(s)} away={isAway(s)} />
          <ActionError error={action.error} />
          <div className="a-btns">
            {running && <StopButton session={s} action={action} />}
            <Link to="/helpers/$id" params={{ id: s.id }} className="a-btn quiet compact" onClick={onClose}>
              {t('peek_open_helpers')}
            </Link>
          </div>
        </>
      )}
    </Sheet>
  )
}
