import { createFileRoute } from '@tanstack/react-router'
import { DeskBar } from '~/components/DeskBar'

// The desktop app's desk bar (Option Space): this page alone, in a small window of its own.
export const Route = createFileRoute('/bar')({
  component: DeskBar,
})
