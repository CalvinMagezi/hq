import { Link } from '@tanstack/react-router'
import { ChevronRight, Inbox } from 'lucide-react'
import { fetchBriefing, type Briefing } from '~/lib/verificationApi'
import { useRefreshOn } from '~/lib/useRefreshOn'
import { verificationActive } from '~/components/tasks/verification/verification'
import { usePolled } from '~/components/sessions/usePolled'
import { tn } from '~/strings'

const POLL_MS = 120_000
const WINDOW_HOURS = 24

/** What is waiting on the owner, as one short row to the page that lists it. Nothing when nothing is. */
export function OpenMattersRowView({ briefing }: { briefing: Pick<Briefing, 'mode' | 'needs_you_total'> | null | undefined }) {
  if (!briefing || !verificationActive(briefing.mode) || briefing.needs_you_total <= 0) return null
  return (
    <div className="a-set an-shortrow">
      <Link to="/tasks/away" className="a-row" data-open-matters>
        <Inbox className="a-ic" aria-hidden="true" />
        <span className="a-row-main">
          <b>{tn('notes_open_matters', briefing.needs_you_total)}</b>
        </span>
        <ChevronRight className="a-ic sm a-muted" aria-hidden="true" />
      </Link>
    </div>
  )
}

/** The row with its data. The full briefing lives on the Tasks away page, not in the Vault. */
export function OpenMattersRow() {
  const found = usePolled('vault-open-matters', () => fetchBriefing(WINDOW_HOURS), POLL_MS, true, true, ['task:sync'])
  useRefreshOn(['task:sync'], found.refresh)
  return <OpenMattersRowView briefing={found.data} />
}
