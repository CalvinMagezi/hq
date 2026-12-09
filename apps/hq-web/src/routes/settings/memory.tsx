import { createFileRoute } from '@tanstack/react-router'
import { MemoryPage } from '~/components/settings/SettingsPages'

export const Route = createFileRoute('/settings/memory')({
  component: MemoryPage,
})
