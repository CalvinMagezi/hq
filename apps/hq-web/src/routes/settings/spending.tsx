import { createFileRoute } from '@tanstack/react-router'
import { SpendingPage } from '~/components/settings/SettingsPages'

export const Route = createFileRoute('/settings/spending')({
  component: SpendingPage,
})
