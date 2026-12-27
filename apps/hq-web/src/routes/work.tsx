import { createFileRoute } from '@tanstack/react-router'
import { WorkPage } from '~/components/work/WorkPage'
import { useHydrated } from '~/lib/useHydrated'

export const Route = createFileRoute('/work')({
  // The job open beside the list.
  validateSearch: (search: Record<string, unknown>): { job?: string } => (typeof search.job === 'string' && search.job ? { job: search.job } : {}),
  component: WorkRoutePage,
})

function WorkRoutePage() {
  const { job } = Route.useSearch()
  // The page is served as the shell drawn for another address: draw ours once React has taken it over.
  return useHydrated() ? <WorkPage job={job} /> : null
}
