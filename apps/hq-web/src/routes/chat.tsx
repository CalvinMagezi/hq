import { createFileRoute, useParams } from '@tanstack/react-router'
import { ChatView } from '~/components/chat/ChatView'

export const Route = createFileRoute('/chat')({
  // `topic` opens that topic beside the chat (from the Vault's topic page); `at` is a message of it to open at.
  validateSearch: (search: Record<string, unknown>): { compose?: '1'; topic?: string; at?: string } => ({
    ...(search.compose === '1' ? { compose: '1' as const } : {}),
    ...(typeof search.topic === 'string' && search.topic ? { topic: search.topic } : {}),
    ...(typeof search.at === 'string' && search.at ? { at: search.at } : {}),
  }),
  component: ChatRoutePage,
})

function ChatRoutePage() {
  const threadId = useParams({ strict: false }).id
  const { topic, at } = Route.useSearch()
  return (
    <div className="h-full w-full">
      <ChatView active threadId={threadId} openTopic={topic ? { id: topic, at } : undefined} />
    </div>
  )
}
