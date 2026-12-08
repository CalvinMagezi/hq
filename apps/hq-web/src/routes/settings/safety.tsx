import { createFileRoute } from '@tanstack/react-router'
import { SafetyPage } from '~/components/settings/SettingsPages'

export const Route = createFileRoute('/settings/safety')({
  component: SafetyPage,
})
