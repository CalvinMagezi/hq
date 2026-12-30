import { createFileRoute } from '@tanstack/react-router'
import { GoalsPage } from '~/components/goals/GoalsPage'

// Reached from Settings and a link, never from the bar: a goal asks for the owner through the
// Inbox, and this page is for looking in (`docs/GOALS.md`).
export const Route = createFileRoute('/goals')({
  validateSearch: (search: Record<string, unknown>): { id?: string } => (typeof search.id === 'string' && search.id ? { id: search.id } : {}),
  component: GoalsPage,
})
