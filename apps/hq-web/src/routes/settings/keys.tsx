import { createFileRoute } from '@tanstack/react-router'
import { KeysPage } from '~/components/settings/SettingsPages'

export const Route = createFileRoute('/settings/keys')({
  component: KeysPage,
})
