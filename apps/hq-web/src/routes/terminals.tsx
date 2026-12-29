import { createFileRoute } from '@tanstack/react-router'
import { TerminalsPage } from '~/components/terminals/TerminalsPage'
import { useNameTheTab } from '~/lib/docTitle'
import { readSearch } from '~/lib/terminalList'
import { t } from '~/strings'

// A live terminal on any of the owner's computers. Reached from Screens and Settings, never from
// the bar.
export const Route = createFileRoute('/terminals')({
  validateSearch: readSearch,
  component: TerminalsRoute,
})

function TerminalsRoute() {
  useNameTheTab(t('terminals_title'))
  return <TerminalsPage search={Route.useSearch()} />
}
