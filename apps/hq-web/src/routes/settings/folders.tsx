import { createFileRoute } from '@tanstack/react-router'
import { FoldersPage } from '~/components/settings/SettingsPages'

export const Route = createFileRoute('/settings/folders')({
  component: FoldersPage,
})
