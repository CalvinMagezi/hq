import { createFileRoute } from '@tanstack/react-router'
import { MessagingPage } from '~/components/settings/SettingsPages'

export const Route = createFileRoute('/settings/messaging')({
  component: MessagingPage,
})
