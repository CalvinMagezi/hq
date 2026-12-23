import { createFileRoute, Link } from '@tanstack/react-router'
import { ArrowLeft, Loader2, MessageSquare } from 'lucide-react'
import { t, tn } from '~/strings'
import { Panes, PaneHead } from '~/components/ui/Panes'
import { TopicNotesSection } from '~/components/vault/TopicNotesSection'
import { useTopicPage } from '~/components/vault/useTopicPage'
import { relTime } from '~/lib/time'
import type { TopicDetail } from '~/lib/topicsApi'
import { LoadFailed } from '~/components/ui/LoadFailed'
import '~/components/vault/notes.css'

export const Route = createFileRoute('/notes/topic/$id')({
    component: TopicPage,
    ssr: false,
})

/** What else the topic holds: its pull requests, tasks and helpers, as a short line of counts (the board's Work row). */
function TopicWork({ detail }: { detail: TopicDetail }) {
    const chips = [
        detail.pullRequests.length > 0 ? tn('topic_chip_prs', detail.pullRequests.length) : null,
        detail.tasks.length > 0 ? tn('topic_chip_tasks', detail.tasks.length) : null,
        detail.sessions.length > 0 ? tn('topic_chip_helpers', detail.sessions.length) : null,
    ].filter((c): c is string => c !== null)
    return chips.length > 0 ? <p className="a-body-sm a-muted">{chips.join(' · ')}</p> : null
}

const back = (
    <Link to="/notes" className="a-ib a-back" aria-label={t('vault_topic_back')}>
        <ArrowLeft className="a-ic" aria-hidden="true" />
    </Link>
)

/**
 * A topic seen from the Vault (V-Phone-Area): where it stands, the notes it holds and the folders it follows, with a way
 * into its chat. It is the same topic and #tag as in the chat; no note moves, and it never opens for Lite or with Topics off.
 */
function TopicPage() {
    const { id } = Route.useParams()
    const { load, refresh } = useTopicPage(id)
    const detail = load.status === 'ready' ? load.detail : null
    const topic = detail?.topic
    return (
        <Panes
            detailLabel={topic?.name ?? t('vault_topics_hd')}
            detail={
                <>
                    <PaneHead title={topic?.name ?? t('vault_topics_hd')} back={back}>
                        {topic && (
                            <Link to="/chat" search={{ topic: topic.id }} className="a-btn compact secondary">
                                <MessageSquare className="a-ic" aria-hidden="true" />
                                {t('vault_topic_open_chat')}
                            </Link>
                        )}
                    </PaneHead>
                    <div className="an-home">
                        {load.status === 'loading' && (
                            <p className="a-body-sm a-muted" role="status">
                                <Loader2 className="a-ic sm animate-spin" aria-hidden="true" /> {t('vault_topic_loading')}
                            </p>
                        )}
                        {load.status === 'failed' && (
                            <LoadFailed
                                text={load.code === 'unknown_topic' ? t('vault_topic_gone') : load.code === 'topics_off' ? t('vault_topic_off') : t('vault_topic_failed')}
                                onRetry={load.code === 'unknown_topic' || load.code === 'topics_off' ? undefined : () => void refresh()}
                            />
                        )}
                        {detail && topic && (
                            <>
                                <p className="a-body-sm a-muted">
                                    #{topic.tag} · {tn('topic_messages', topic.messageCount)} · {t('vault_topic_last', { when: relTime(topic.lastActivityAt) })}
                                </p>
                                <TopicWork detail={detail} />
                                {detail.summary && (
                                    <div className="hq-topic-stands">
                                        <span className="a-grp">{t('topic_where_it_stands')}</span>
                                        <p className="a-body-sm">{detail.summary}</p>
                                    </div>
                                )}
                                <TopicNotesSection detail={detail} onChanged={() => void refresh()} />
                            </>
                        )}
                    </div>
                </>
            }
        />
    )
}
