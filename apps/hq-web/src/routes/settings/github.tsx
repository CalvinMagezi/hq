import { createFileRoute } from '@tanstack/react-router'
import { GithubPage } from '~/components/settings/SettingsPages'

export const Route = createFileRoute('/settings/github')({
  component: GithubPage,
})
