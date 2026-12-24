import { t } from '~/strings'
import { standsMarkdown } from '~/lib/topicStands'
import { MarkdownViewer } from '../MarkdownViewer'

/** "Where it stands": HQ's own summary of a topic, on its page and in the chat's topic pane. Nothing until there is one. */
export function TopicStands({ summary }: { summary: string | null | undefined }) {
  const text = summary ? standsMarkdown(summary) : ''
  if (!text) return null
  return (
    <div className="hq-topic-stands">
      <span className="a-grp">{t('topic_where_it_stands')}</span>
      <MarkdownViewer content={text} bare />
    </div>
  )
}
