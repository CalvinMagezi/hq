import { Link } from '@tanstack/react-router'
import { useQuery } from '@tanstack/react-query'
import { Hash } from 'lucide-react'
import { t } from '~/strings'
import { shortAge } from '~/lib/time'
import { topicsApi, type Topic } from '~/lib/topicsApi'
import { useVaultTopicsOn } from '~/lib/vaultTopics'
import './notes.css'

/** How many topics the home names: the ones worked on lately. The rest are found by #tag in search; there is no list screen. */
export const HOME_TOPICS = 6

/**
 * The topics worked on lately, as one row of chips on Vault home (V-Web-Home): the open ones, the newest first. Nothing
 * shows without chat (Lite), with Topics off, with none open, or when they can't be read: it is a shortcut, not a place.
 */
export function TopicsRow() {
  const on = useVaultTopicsOn()
  const q = useQuery({ queryKey: ['vault', 'topics', 'open'], queryFn: () => topicsApi.list({ state: 'open', limit: HOME_TOPICS }), enabled: on, staleTime: 30_000, retry: false })
  return on ? <TopicsRowView topics={q.data ?? []} /> : null
}

/** Open topics, newest activity first, at most the few the home names. */
export const homeTopics = (topics: Topic[]): Topic[] => topics.filter((x) => x.state === 'open').sort((a, b) => b.lastActivityAt.localeCompare(a.lastActivityAt)).slice(0, HOME_TOPICS)

export function TopicsRowView({ topics: all }: { topics: Topic[] }) {
  const topics = homeTopics(all)
  if (topics.length === 0) return null
  return (
    <section aria-label={t('vault_topics_hd')} data-home-section={t('vault_topics_hd')}>
      <p className="a-grp">
        {t('vault_topics_hd')}
        <em className="a-count">{topics.length}</em>
      </p>
      <div className="a-chips an-topics-row" role="group" aria-label={t('vault_topics_row_label')}>
        {topics.map((x) => (
          <Link key={x.id} to="/notes/topic/$id" params={{ id: x.id }} className="a-chip" aria-label={t('vault_topic_open_label', { name: x.name })}>
            <Hash className="a-ic xs" aria-hidden="true" />
            <span className="an-topic-name">{x.name}</span>
            {x.lastActivityAt && <span className="a-body-sm a-muted">{shortAge(x.lastActivityAt)}</span>}
          </Link>
        ))}
      </div>
      <p className="a-cap a-muted">{t('vault_topics_quiet_hint')}</p>
    </section>
  )
}
