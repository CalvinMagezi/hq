import { useNavigate } from '@tanstack/react-router'
import { useThreadStore, type ThreadMessage } from '~/store/threadStore'
import { toastAlert, useToasts } from '~/lib/toast'
import { makeTaskDraft, saveReplyToVault } from '~/lib/saveReply'
import { t } from '~/strings'
import { threadApi } from '~/lib/threadApi'
import { nextStarToast, rememberStarToast } from '~/lib/starToast'
import { type MadeNote } from '~/lib/replySources'
import { useVaultNoteStore } from '~/store/vaultNoteStore'
import { readPaneMode } from '~/lib/paneMode'
import { type useDraft } from './draftStore'

interface Args {
  activeThreadId: string | null
  setShelfOpen: (open: boolean) => void
  draft: ReturnType<typeof useDraft>
  focusInput: () => void
}

/** What the person does to one message or to the chat itself: star, keep, make a task, close off, open a made note. */
export function useChatActions({ activeThreadId, setShelfOpen, draft, focusInput }: Args) {
  const navigate = useNavigate()
  const threads = useThreadStore((s) => s.threads)

  /** Stars or unstars a message: shown at once, put back if HQ refuses. The first few stars say where the message went. */
  const starMessage = (m: ThreadMessage) => {
    const next = !m.starred
    const store = useThreadStore.getState()
    store.patchMessage(m.threadId, m.messageId, { starred: next || undefined })
    void threadApi
      .starMessage(m.threadId, m.messageId, next)
      .then(() => {
        if (!next || !nextStarToast()) return
        rememberStarToast()
        useToasts.getState().push({
          text: t('chat_star_saved'),
          kind: 'status',
          undo: async () => {
            store.patchMessage(m.threadId, m.messageId, { starred: undefined })
            await threadApi.starMessage(m.threadId, m.messageId, false)
          },
          restored: t('chat_star_removed'),
          action: { label: t('chat_star_open_shelf'), run: () => setShelfOpen(true) },
        })
      })
      .catch(() => {
        store.patchMessage(m.threadId, m.messageId, { starred: m.starred })
        toastAlert(t('chat_star_failed'))
      })
  }

  /** Keeps a reply as a note. The toast says so, offers to open it, and Undo puts it in the Trash. */
  const saveReply = (m: ThreadMessage) => {
    void saveReplyToVault(m.content, m.messageId)
      .then(({ path, undo }) =>
        useToasts.getState().push({
          text: t('chat_saved_vault'),
          kind: 'status',
          undo,
          restored: t('chat_save_removed'),
          action: { label: t('chat_saved_open'), run: () => void navigate({ to: '/notes/$', params: { _splat: path } }) },
        }),
      )
      .catch(() => toastAlert(t('chat_save_failed')))
  }

  /** A task is HQ's to make, so the request goes in the composer for the person to read and send. */
  const makeTaskFrom = (m: ThreadMessage) => {
    draft.setText(makeTaskDraft(m.content))
    focusInput()
  }

  /** The person closes the chat off from memory, or opens it again. It shows at once; if HQ refuses, it goes back. */
  const togglePrivate = () => {
    if (!activeThreadId) return
    const id = activeThreadId
    const thread = threads.find((x) => x.threadId === id)
    const before = thread?.private === true
    useThreadStore.getState().updateThread(id, { private: !before })
    threadApi.setPrivate(id, !before).catch(() => {
      useThreadStore.getState().updateThread(id, { private: before })
      toastAlert(t('chat_private_failed'))
    })
  }

  /** A made note opens in a Peek over the chat; "Never" in Settings opens it as a page in the Vault instead. */
  const openMade = (note: MadeNote) => {
    if (readPaneMode() === 'never') void navigate({ to: '/notes/$', params: { _splat: note.path } })
    else useVaultNoteStore.getState().openNote(note.path)
  }

  return { starMessage, saveReply, makeTaskFrom, togglePrivate, openMade }
}
