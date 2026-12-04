import { useCallback } from 'react'
import { useNavigate } from '@tanstack/react-router'
import { useThreadStore, type ThreadMessage } from '~/store/threadStore'
import { toastUndo, toastAlert, useToasts } from '~/lib/toast'
import { makeTaskDraft, saveReplyToVault } from '~/lib/saveReply'
import { failureLine } from '~/lib/version'
import { t } from '~/strings'
import { sharedConnectionNow } from '~/lib/connection'
import { archiveChatKey } from '~/lib/failureWords'
import { threadApi, refreshThreads } from '~/lib/threadApi'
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

/** What the person does to one message or to the chat itself: star, keep, make a task, rename, close off, archive, open a made note. */
export function useChatActions({ activeThreadId, setShelfOpen, draft, focusInput }: Args) {
  const navigate = useNavigate()
  const setActiveThread = useThreadStore((s) => s.setActiveThread)
  const threads = useThreadStore((s) => s.threads)

  const archiveThread = useCallback(async (id: string) => {
    // The main chat is never archived (HQ refuses it too): every app writes to it.
    if (useThreadStore.getState().threads.some((x) => x.threadId === id && x.main)) return
    try {
      await threadApi.archiveThread(id)
      const next = useThreadStore.getState().threads.filter((t) => t.threadId !== id)
      useThreadStore.getState().setThreads(next)
      if (useThreadStore.getState().activeThreadId === id) setActiveThread(next.find((x) => x.main)?.threadId ?? next[0]?.threadId ?? null)
      toastUndo(
        t('undo_chat_archived'),
        async () => {
          await threadApi.unarchiveThread(id)
          await refreshThreads()
        },
        t('restored_chat'),
        'undo.chat_archived',
      )
    } catch (err) {
      console.error('ChatView: failed to archive chat', err)
      toastAlert(failureLine(err, 'fail_archive_chat_newer', t(archiveChatKey(sharedConnectionNow()))))
    }
  }, [setActiveThread])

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

  /** The person names the chat. It shows at once; if HQ refuses, the old name comes back. */
  const renameChat = (next: string) => {
    if (!activeThreadId) return
    const id = activeThreadId
    const before = threads.find((x) => x.threadId === id)?.title
    useThreadStore.getState().updateThread(id, { title: next })
    threadApi.renameThread(id, next).catch(() => {
      if (before !== undefined) useThreadStore.getState().updateThread(id, { title: before })
      toastAlert(t('chat_rename_failed'))
    })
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

  return { archiveThread, starMessage, saveReply, makeTaskFrom, renameChat, togglePrivate, openMade }
}
