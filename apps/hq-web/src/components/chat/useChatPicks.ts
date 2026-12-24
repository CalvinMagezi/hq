import { type Dispatch, type SetStateAction } from 'react'
import { useHQStore } from '~/store/hqStore'
import type { ThreadMessage } from '~/store/threadStore'
import { t } from '~/strings'
import { type useChatOutbox } from './useChatOutbox'
import { answerOffer } from '~/lib/offersApi'
import { type ChatAttachment } from '~/lib/chatUploads'
import { type useDraft } from './draftStore'
import { type SendMarks } from './chatViewTypes'

interface Args {
  activeThreadId: string | null
  /** A reply is streaming into this chat. */
  liveTurn: boolean
  connected: boolean
  draft: ReturnType<typeof useDraft>
  outboxChat: ReturnType<typeof useChatOutbox>
  offRecord: boolean
  sendChat: (tid: string, content: string, files: ChatAttachment[], replaceFrom?: string, marks?: SendMarks) => void
  setReplyTo: Dispatch<SetStateAction<ThreadMessage | null>>
  focusInput: () => void
}

/** What a tap on a suggestion does: answer an offer, press a quick reply, take a next step. Each sends, or fills the composer when it cannot send. */
export function useChatPicks({ activeThreadId, liveTurn, connected, draft, outboxChat, offRecord, sendChat, setReplyTo, focusInput }: Args) {
  /** Yes sends the offer's request, or puts it in the composer when it needs the person's words. */
  const answerOfferOn = (m: ThreadMessage, yes: boolean) => {
    const offer = m.offer
    if (!offer || !activeThreadId) return
    void answerOffer(activeThreadId, m.messageId, yes ? 'yes' : 'not_now').catch((err) =>
      console.warn('ChatView: could not record the answer to an offer', err),
    )
    if (!yes) return
    if (offer.send && connected && !liveTurn) {
      sendChat(activeThreadId, offer.reply, [])
      return
    }
    draft.setText(offer.reply)
    focusInput()
  }

  /**
   * A quick-reply button sends its text as the reply to its card. While HQ is busy or out of reach a suggestion waits in line, so
   * several can be tapped one after the other; an answer to a question goes to the composer on that card instead.
   */
  const pickQuickReply = async (card: ThreadMessage, text: string) => {
    if (!activeThreadId) return
    const suggested = card.quickKind === 'next' || card.quickKind === 'steps'
    if (connected && !liveTurn) {
      sendChat(activeThreadId, text, [], undefined, { replyTo: card.quickKind === 'next' ? undefined : card.messageId, offRecord })
      return
    }
    // What waits in line is plain words, so an off-the-record tap waits in the composer.
    if (suggested && !offRecord && outboxChat.enabled) {
      // It is waiting already: a second tap must not ask twice.
      if (outboxChat.entries.some((e) => (e.payload as { content?: string }).content === text)) return
      const refused = await outboxChat.queue(activeThreadId, text)
      if (refused) useHQStore.getState().setSystemNotice(refused)
      return
    }
    if (!suggested) setReplyTo(card)
    draft.setText(text)
    focusInput()
  }

  /** A next step sends its request, or fills the composer when the socket is busy or down. */
  const pickNextStep = (prompt: string) => {
    if (!activeThreadId) return
    if (connected && !liveTurn) {
      sendChat(activeThreadId, prompt, [])
      return
    }
    draft.setText(prompt)
    focusInput()
  }

  /** The line goes at once; the person is told whether it was scheduled. */
  const scheduleOfferOn = (m: ThreadMessage, at: number) => {
    if (!m.offer || !activeThreadId) return
    const notice = useHQStore.getState().setSystemNotice
    void answerOffer(activeThreadId, m.messageId, 'scheduled', at)
      .then(() => notice(t('chat_offer_scheduled')))
      .catch((err) => {
        console.warn('ChatView: could not schedule an offer', err)
        notice(t('chat_offer_schedule_failed'))
      })
  }

  return { answerOfferOn, pickQuickReply, pickNextStep, scheduleOfferOn }
}
