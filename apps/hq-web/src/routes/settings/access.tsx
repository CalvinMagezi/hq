import { createFileRoute } from '@tanstack/react-router'
import { AccessPage } from '~/components/settings/SettingsPages'

export const Route = createFileRoute('/settings/access')({
  component: AccessPage,
})
