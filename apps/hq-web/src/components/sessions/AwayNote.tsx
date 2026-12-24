import type { HarnessSession } from '~/lib/sessionsApi'
import { computerInSentence } from '~/lib/names'
import { t } from '~/strings'
import { helperState } from './SessionRow'

/** Why a running helper cannot be written to: its computer is away, or HQ lost it. */
export function AwayNote({ session: s }: { session: HarnessSession }) {
  return (
    <p role="status" className="a-body-sm a-warn-t">
      {helperState(s) === 'lost' ? t('helpers_lost_note') : t('helpers_offline_note', { computer: computerInSentence(s.host) })}
    </p>
  )
}
