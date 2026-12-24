import { createFileRoute, useParams } from '@tanstack/react-router'
import { TopicsPage } from '~/components/topics/TopicsPage'

export const Route = createFileRoute('/topics')({
  // `at` is a message of the open topic to open it at (a search result).
  validateSearch: (search: Record<string, unknown>): { at?: string } => (typeof search.at === 'string' && search.at ? { at: search.at } : {}),
  component: TopicsRoutePage,
})

function TopicsRoutePage() {
  const id = useParams({ strict: false }).id
  const { at } = Route.useSearch()
  return <TopicsPage id={id} at={at} />
}
