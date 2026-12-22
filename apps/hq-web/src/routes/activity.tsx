import { createFileRoute } from '@tanstack/react-router'
import { ActivityPage, type ActivitySearch } from '~/components/activity/ActivityPage'
import { WHENS, type When } from '~/lib/agentActivityApi'
import { useNameTheTab } from '~/lib/docTitle'
import { t } from '~/strings'

// What helpers and connections did, and what can reach HQ. Reached from Settings and Helpers, never
// from the bar: it is where a person looks in on work done without them.
export const Route = createFileRoute('/activity')({
  validateSearch: (search: Record<string, unknown>): ActivitySearch => ({
    ...(WHENS.includes(search.when as When) ? { when: search.when as When } : {}),
    ...(typeof search.who === 'string' && search.who ? { who: search.who } : {}),
    ...(search.tab === 'reach' ? { tab: 'reach' as const } : {}),
  }),
  component: ActivityRoute,
})

function ActivityRoute() {
  useNameTheTab(t('act_title'))
  const search = Route.useSearch()
  const navigate = Route.useNavigate()
  return <ActivityPage search={search} onSearch={(next) => void navigate({ search: next, replace: true })} />
}
