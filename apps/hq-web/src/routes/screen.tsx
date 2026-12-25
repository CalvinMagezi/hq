import { createFileRoute } from '@tanstack/react-router'
import { ScreenPage } from '~/components/screen/ScreenPage'
import { useNameTheTab } from '~/lib/docTitle'
import { t } from '~/strings'

// A computer's screen, to see it and to click and type on it from wherever the owner is. Reached
// from Settings and from the phone app, never from the bar.
export const Route = createFileRoute('/screen')({
  validateSearch: (search: Record<string, unknown>): { on?: string } => (typeof search.on === 'string' && search.on ? { on: search.on } : {}),
  component: ScreenRoute,
})

function ScreenRoute() {
  useNameTheTab(t('screen_title'))
  const { on } = Route.useSearch()
  const navigate = Route.useNavigate()
  return <ScreenPage computer={on} onComputer={(host) => void navigate({ search: { on: host }, replace: true })} />
}
