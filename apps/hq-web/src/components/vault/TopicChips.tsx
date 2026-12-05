import { useState } from 'react'
import { Link } from '@tanstack/react-router'
import { useQueryClient } from '@tanstack/react-query'
import { Hash, Plus } from 'lucide-react'
import { t } from '~/strings'
import { TopicPicker } from '~/components/chat/TopicPicker'
import { topicsApi, type Topic, type TopicRef } from '~/lib/topicsApi'
import { runAction } from '~/lib/topicActions'
import { vaultKeys } from '~/lib/queries'
import { useVaultTopicsOn } from '~/lib/vaultTopics'
import './notes.css'

interface Props {
  /** The vault path of the note or the folder. */
  path: string
  kind: 'note' | 'folder'
  /** The topics the answer for this path named, at most five. */
  topics: TopicRef[]
}

/**
 * The topics a note or a folder belongs to, as chips that open the topic's page (V-Phone-Note, V-Phone-Folder), and the way
 * to give it one: pick a topic or name a new one. Nothing shows without chat (Lite), with Topics off or on an old server.
 */
export function TopicChips({ path, kind, topics }: Props) {
  const on = useVaultTopicsOn()
  const [picking, setPicking] = useState(false)
  const client = useQueryClient()
  if (!on) return null

  const refresh = () => void client.invalidateQueries({ queryKey: vaultKeys.note(path) })
  const put = async (topic: Pick<Topic, 'id' | 'name'>) => {
    const out = await runAction(
      () => (kind === 'folder' ? topicsApi.bindFolder(topic.id, path) : topicsApi.addNote(topic.id, path)),
      () => t(kind === 'folder' ? 'vault_topic_done_bind' : 'vault_topic_done_add_note', { name: topic.name }),
    )
    if (out.ok) {
      setPicking(false)
      refresh()
    }
  }
  const create = async (name: string) => {
    const made = await runAction(() => topicsApi.create(name), () => '', true)
    const topic = made.ok ? made.result.topics[0] : undefined
    if (topic) await put(topic)
  }

  return (
    <div className="a-chips an-topic-chips" role="group" aria-label={t('vault_topic_chips_label')}>
      {topics.map((x) => (
        <Link key={x.id} to="/notes/topic/$id" params={{ id: x.id }} className="a-chip" aria-label={t('vault_topic_open_label', { name: x.name })}>
          <Hash className="a-ic xs" aria-hidden="true" />
          {x.tag}
        </Link>
      ))}
      <button type="button" className="a-chip" aria-haspopup="dialog" onClick={() => setPicking(true)}>
        <Plus className="a-ic xs" aria-hidden="true" />
        {t(kind === 'folder' ? 'vault_topic_add_folder' : 'vault_topic_add_note')}
      </button>
      {picking && (
        <TopicPicker
          title={t(kind === 'folder' ? 'vault_topic_add_folder_title' : 'vault_topic_add_note_title')}
          exclude={topics.map((x) => x.id)}
          onClose={() => setPicking(false)}
          onPick={(topic) => void put(topic)}
          onCreate={(name) => void create(name)}
        />
      )}
    </div>
  )
}
