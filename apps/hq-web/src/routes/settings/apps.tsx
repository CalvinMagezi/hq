import { createFileRoute } from '@tanstack/react-router'
import { AppNotesPage } from '~/components/settings/SettingsPages'

export const Route = createFileRoute('/settings/apps')({
  component: AppNotesPage,
})
