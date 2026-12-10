import { createFileRoute } from '@tanstack/react-router'
import { DevicesPage } from '~/components/settings/SettingsPages'

export const Route = createFileRoute('/settings/devices')({
  component: DevicesPage,
})
