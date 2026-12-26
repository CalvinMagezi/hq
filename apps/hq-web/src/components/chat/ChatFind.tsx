import { useState } from 'react'
import { BookOpen, Library, Search } from 'lucide-react'
import { t } from '~/strings'
import { Sheet } from '../ui/Sheet'
import { ChatSearchResults, searchIsLive } from './ChatSearchResults'
import { useTopicsUi } from './TopicsContext'
import { ShelfSheet } from './ShelfSheet'
import './chat.css'

interface Props {
  onClose: () => void
  /** A result's "Open chat": it opens that earlier chat (the chat bar offers the way back to the main one). */
  onOpenChat: (threadId: string) => void
}

/**
 * How anything said before is found now that there is one long chat: the words in it and the Shelf of files and
 * links, with a way on to the Vault's notes. Earlier chats are kept; they come up as results, never as a list to choose from.
 */
export function ChatFind({ onClose, onOpenChat }: Props) {
  const [query, setQuery] = useState('')
  const [shelfOpen, setShelfOpen] = useState(false)
  const ui = useTopicsUi()
  const searching = searchIsLive(query)
  // With topics on, the same field also finds topics by name and #tag.
  const placeholder = ui.enabled ? t('topic_search_placeholder') : t('chat_search_chats')
  const open = (id: string) => {
    setShelfOpen(false)
    onOpenChat(id)
  }
  const searchVault = () => {
    onClose()
    window.dispatchEvent(new CustomEvent('hq:open-search', { detail: { scope: 'notes', q: query.trim() } }))
  }

  return (
    <Sheet title={t('chat_find_title')} placement="bottom" className="hq-chats-sheet" onClose={onClose}>
      <div className="hq-chat-list">
        <div className="hq-chat-list-find">
          <div className="a-search">
            <label className="a-sr" htmlFor="hq-chat-find">
              {placeholder}
            </label>
            <Search className="a-ic sm" aria-hidden="true" />
            <input id="hq-chat-find" type="search" autoFocus data-autofocus value={query} onChange={(e) => setQuery(e.target.value)} placeholder={placeholder} />
          </div>
          <button type="button" className="a-btn quiet compact hq-shelf-open" onClick={() => setShelfOpen(true)}>
            <Library className="a-ic sm" aria-hidden="true" />
            {t('shelf_title')}
          </button>
          {/* This sheet searches what was said. A note with the same words is in the Vault. */}
          {searching && (
            <button type="button" className="a-btn quiet compact hq-find-vault" onClick={searchVault}>
              <BookOpen className="a-ic sm" aria-hidden="true" />
              <span>{t('settings_find_vault', { query: query.trim() })}</span>
            </button>
          )}
        </div>
        {shelfOpen && <ShelfSheet onClose={() => setShelfOpen(false)} onOpenChat={open} />}
        <div className="hq-chat-list-rows">
          {searching ? <ChatSearchResults
              query={query}
              onOpenChat={open}
              onShowTopic={(topic, messageId) => {
                ui.openTopic(topic, { messageId })
                onClose()
              }}
            /> : <p className="a-body-sm a-muted hq-chat-find-hint">{t('chat_find_hint')}</p>}
        </div>
      </div>
    </Sheet>
  )
}
