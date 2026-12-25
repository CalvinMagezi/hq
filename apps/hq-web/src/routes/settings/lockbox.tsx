import { createFileRoute } from '@tanstack/react-router'
import { LockboxPage } from '~/components/settings/SettingsPages'

export const Route = createFileRoute('/settings/lockbox')({
  component: LockboxPage,
})
