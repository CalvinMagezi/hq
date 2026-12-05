import { useState } from 'react'
import { useNavigate } from '@tanstack/react-router'
import { ChevronRight, Star } from 'lucide-react'
import { ShelfSheet } from '~/components/chat/ShelfSheet'
import { t } from '~/strings'

/** The way from the Vault to the messages you starred in chat: the Shelf's Saved list, each item naming its chat. */
export function StarredRow() {
  const [open, setOpen] = useState(false)
  const navigate = useNavigate()
  return (
    <>
      <div className="a-set an-shortrow">
        <button type="button" className="a-row" onClick={() => setOpen(true)}>
          <Star className="a-ic" aria-hidden="true" />
          <span className="a-row-main">
            <b>{t('vault_chat_starred')}</b>
          </span>
          <ChevronRight className="a-ic sm a-muted" aria-hidden="true" />
        </button>
      </div>
      {open && (
        <ShelfSheet
          initialTab="saved"
          onClose={() => setOpen(false)}
          onOpenChat={(id) => {
            setOpen(false)
            void navigate({ to: '/chat/$id', params: { id } })
          }}
        />
      )}
    </>
  )
}
