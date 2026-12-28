import { createFileRoute } from '@tanstack/react-router'
import { SendPage } from '~/components/send/SendPage'
import { useNameTheTab } from '~/lib/docTitle'
import { t } from '~/strings'

// Text to copy from one device to another (`docs/SEND_TO_DEVICES.md`). Reached from Settings and from
// the Inbox line that says text is waiting, never from the bar.
export const Route = createFileRoute('/send')({
  component: SendRoute,
})

function SendRoute() {
  useNameTheTab(t('send_title'))
  return <SendPage />
}
