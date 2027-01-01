import { createFileRoute } from '@tanstack/react-router'
import { GraphPage } from '~/components/graph/GraphPage'

// The owner's notes and tasks as one picture. Opened from Notes and Tasks, never from the bar.
export const Route = createFileRoute('/graph')({
  component: GraphPage,
  ssr: false,
})
