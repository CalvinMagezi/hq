import { createFileRoute } from '@tanstack/react-router'
import { BackupPage } from '~/components/settings/SettingsPages'

export const Route = createFileRoute('/settings/backup')({
  component: BackupPage,
})
