import { t } from '~/strings'
import type { Topic } from './topicsApi'

/** A topic row's line: the task to look at, and how many more there are. */
export function openWorkLine(work: NonNullable<Topic['openWork']>): string {
  const line = t(work.status === 'ready_for_review' ? 'topic_open_line_review' : 'topic_open_line_blocked', { title: work.title })
  return work.count > 1 ? t('topic_open_line_more', { line, n: work.count - 1 }) : line
}
