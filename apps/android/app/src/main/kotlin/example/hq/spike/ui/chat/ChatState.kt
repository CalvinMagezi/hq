package example.hq.spike.ui.chat

import example.hq.spike.data.StreamMark
import example.hq.spike.data.Advice
import example.hq.spike.data.AdviceRunning
import example.hq.spike.data.Offer
import example.hq.spike.data.QuickKind
import example.hq.spike.data.ToolStep
import example.hq.spike.data.WorkMeta
import example.hq.spike.ui.chat.blocks.Attachment
import example.hq.spike.ui.chat.blocks.Attachments

enum class Speaker { User, Reply }

/** A message sent while HQ was working: HQ holds it, then uses it in the reply it is writing. */
enum class Steer { Waiting, Used }

data class UiMessage(
    val id: String,
    val speaker: Speaker,
    val text: String,
    val tools: List<ToolStep> = emptyList(),
    /** True for a question shown at once, before the server has saved it. */
    val sending: Boolean = false,
    /** True when the send did not reach HQ and can be tried again with the same client id. */
    val notSent: Boolean = false,
    /** Server-saved copy of the client id sent by this phone, used to deduplicate on reconnect. */
    val clientId: String? = null,
    /** Shown in a topic's chat but said in another one (read from the topic's page): edit, regenerate and reply belong there. */
    val elsewhere: Boolean = false,
    /** When the server saved it; blank for a reply that just finished in this session. */
    val createdAt: String = "",
    val files: List<Attachment> = emptyList(),
    /** The owner asked this by voice. */
    val spoken: Boolean = false,
    val offer: Offer? = null,
    /** The answers this card offers as buttons, chosen at the source; a tap sends one as the reply to this card. */
    val quickReplies: List<String> = emptyList(),
    /** Whether those buttons are a question's answers, steps to tick off, or what to say next. */
    val quickKind: QuickKind = QuickKind.Ask,
    /** The settings cards under this reply, by id; each is read from HQ when it is drawn. */
    val settingsCards: List<String> = emptyList(),
    /** Outside-text source that tainted this reply (`meta.taint`), when non-null. */
    val taint: String? = null,
    /** Waiting on this phone to be sent ([example.hq.spike.data.ChatOutbox]): offline, or behind a reply still running. */
    val queued: Boolean = false,
    /** A waiting message HQ would not take, with HQ's reason; it stays until Try again or Remove. */
    val refused: String? = null,
    /** A waiting message held for 24 hours: it is not sent until Send now. */
    val waited: Boolean = false,
    /** The id of the message this one answers (swipe or Reply), shown as a quote line above it. */
    val replyTo: String? = null,
    /** Saved to the Shelf by the owner. */
    val starred: Boolean = false,
    /** Sent off the record, or HQ's reply to such a message: kept out of HQ's memory, summaries and search. */
    val offRecord: Boolean = false,
    /** The piece of work that wrote this message and whether it is an owner-facing notice; the chat groups helper lines by it. */
    val work: WorkMeta = WorkMeta(),
    /** The topic a waiting message was written in, so it is sent into it and drawn on its page. */
    val topic: String? = null,
    /** Sent while HQ was working: [Steer.Waiting] until HQ takes it into the reply at its next step, then [Steer.Used] until that reply ends. */
    val steer: Steer? = null,
    /** Second opinions an advisor gave on this reply, drawn as chips under it. */
    val advice: List<Advice> = emptyList(),
    /** The job this message started beside the chat, or the one this answer came from. */
    val stream: StreamMark? = null,
    /** A waiting message that is to start a job of its own, so it does not wait for the running reply. */
    val newStream: Boolean = false,
) {
    companion object {
        /** A saved message: the attachment marker the server appends is split off into [files]. */
        fun saved(id: String, speaker: Speaker, content: String, tools: List<ToolStep> = emptyList(), createdAt: String = "", spoken: Boolean = false, offer: Offer? = null, clientId: String? = null, replyFiles: List<Attachment> = emptyList(), marks: Marks = Marks(), quickReplies: List<String> = emptyList(), work: WorkMeta = WorkMeta(), settingsCards: List<String> = emptyList(), taint: String? = null, advice: List<Advice> = emptyList(), quickKind: QuickKind = QuickKind.Ask, stream: StreamMark? = null): UiMessage {
            // Only the user's own messages carry the marker; a model reply that contains one is just text.
            if (speaker != Speaker.User) return UiMessage(id, speaker, content, tools, createdAt = createdAt, files = replyFiles, offer = offer, quickReplies = quickReplies, quickKind = quickKind, settingsCards = settingsCards, taint = taint, clientId = clientId, replyTo = marks.replyTo, starred = marks.starred, offRecord = marks.offRecord, work = work, advice = advice, stream = stream)
            val (text, files) = Attachments.split(content)
            return UiMessage(id, speaker, text, tools, createdAt = createdAt, files = files, spoken = spoken, clientId = clientId, replyTo = marks.replyTo, starred = marks.starred, offRecord = marks.offRecord, work = work, stream = stream)
        }
    }
}

/** The message a search result opened at; [nonce] changes on each open so the same message can be asked for twice. */
data class Focus(
    val id: String,
    val nonce: Int = 0,
    /** The `item_id` of the card or marker that stands for the message when topics hide it. */
    val itemId: String? = null,
)

/** A saved message's marks as the server stored them. */
data class Marks(val replyTo: String? = null, val starred: Boolean = false, val offRecord: Boolean = false)

data class LiveStep(val step: ToolStep, val done: Boolean) {
    val id: String get() = step.id
    val line: StepLine get() = ToolWords.line(step)
}

/** The reply that is being written right now. */
data class LiveReply(
    val text: String = "",
    val steps: List<LiveStep> = emptyList(),
    /** Advisors asked and not yet answered: the live indicator shows while this is not empty. */
    val advising: List<AdviceRunning> = emptyList(),
    /** Advisors that have answered during this reply, kept so the chip is there the moment the reply is saved. */
    val advice: List<Advice> = emptyList(),
) {
    /** The step running now, said in the headline; null while HQ is only thinking. */
    val headline: StepLine? get() = steps.lastOrNull { !it.done }?.line
}

enum class Group(val label: String) { Today("Today"), Yesterday("Yesterday"), Week("Previous 7 days"), Older("Older") }

data class ChatRow(
    val id: String,
    val title: String,
    val subtitle: String,
    /** Marked Private: search on this phone leaves it out unless the app is unlocked. */
    val isPrivate: Boolean = false,
)

data class ChatUiState(
    val threadId: String? = null,
    /** The messages shown are the copy kept on this phone, saved at this time (epoch millis); null once HQ has sent them again. */
    val savedAtMs: Long? = null,
    /** An earlier chat is open (from a search result or a link), not the main chat: the screen offers the way back. */
    val earlier: Boolean = false,
    val title: String = NEW_CHAT,
    val messages: List<UiMessage> = emptyList(),
    val live: LiveReply? = null,
    /** The last reply did not finish; the card offers Retry. */
    val failed: Boolean = false,
    val connected: Boolean = true,
    /** The phone has had no working internet for 3 s: a message sent now waits on the phone and goes when it is back. */
    val offline: Boolean = false,
    /** When the socket dropped (epoch milliseconds), so the status line can say how old what is shown is. */
    val offlineSince: Long? = null,
    val draft: String = "",
    /** The microphone is filling the box: words appear in [draft] as they are said, and the field takes the cursor from here. */
    val dictation: DictationUi = DictationUi(),
    /** Words in [draft] that dictation may have misheard, with what was more likely said. Offered, never applied by itself. */
    val wordFixes: List<online.agenthq.lexicon.WordFix> = emptyList(),
    /** Goes up each time a link asks for the composer (hq://chat?compose=1); the field takes focus and the keyboard on every change. */
    val focusDraft: Int = 0,
    /** The [focusDraft] the composer has already acted on, so a count left over from before does not open the keyboard each time the box comes back on screen. */
    val focusServed: Int = 0,
    /** Goes up each time a message is sent from the composer, so the field clears focus and hides the keyboard. */
    val composerSent: Int = 0,
    /** Goes up each time a message is sent, so the conversation scrolls back to the newest item. */
    val scrollToBottom: Int = 0,
    /** The empty chat's chips from HQ (`GET /api/capabilities`); null until it answers. */
    val suggestions: List<Suggestion>? = null,
    val notice: Notice? = null,
    val chats: List<ChatRow> = emptyList(),
    /** A chart or a table on its own page, over the whole shell. */
    val page: Page? = null,
    val note: NoteSheet? = null,
    /** The note being fetched after a tap, so its chip can say "Opening…". */
    val openingNote: String? = null,
    val missingNotes: Set<String> = emptySet(),
    /** Notes and tasks attached to the next message, shown as chips above the field. */
    val contexts: List<ContextRef> = emptyList(),
    val files: List<PendingFile> = emptyList(),
    val addOpen: Boolean = false,
    val picker: Picker? = null,
    /** The message whose long-press sheet is open. */
    val pressed: String? = null,
    /** The reply whose "What HQ used" sheet is open. */
    val used: String? = null,
    /** A saved question being edited; the next send replaces it and what came after. */
    val editing: String? = null,
    /** The message the next send answers (swipe or Reply); shown as a bar above the field. */
    val replyingTo: String? = null,
    /** The composer's off-the-record switch. It stays on for each send until the owner turns it off. */
    val offRecord: Boolean = false,
    /** Older messages are still on the server beyond what is loaded. */
    val hasOlder: Boolean = false,
    /** A search result opened the chat part way back: newer messages exist beyond what is shown, and live replies wait until the way back to the latest. */
    val hasNewer: Boolean = false,
    /** The message a search result opened at: the list scrolls to it and marks it for a moment. */
    val focus: Focus? = null,
    val noteMenu: Boolean = false,
    val export: ExportState? = null,
    /** What the answered offer says in the slot above the composer, until the next message or a few seconds pass. */
    val offerResult: OfferResult? = null,
    /** False once HQ has refused Later (an HQ without the route), so the slot stops offering it. */
    val laterSupported: Boolean = true,
    /** Replies whose offer the person answered; a reload never shows one of them again. */
    val answeredOffers: Set<String> = emptySet(),
    /** What HQ says is pending while the chat is idle (`GET /api/suggestions/now`); empty until it answers. */
    val now: List<NowSuggestion> = emptyList(),
    /** Epoch millis before which [now] stays unseen: a reply just finished, so HQ waits out a quiet gap ([NowSuggestions.QUIET_GAP_MS]) before it mentions anything. 0 shows them at once. */
    val nowShowAt: Long = 0L,
    /** The last pill HQ chose was removed: show none (not the fixed three) until the next refresh. */
    val pillsCleared: Boolean = false,
    /** False once HQ has no fewer or never route, so a pill's long-press menu is not offered. */
    val pillChoices: Boolean = true,
    /** The morning, midday or evening brief HQ has for now (`GET /api/briefs/current`); null when there is none. */
    val brief: Brief? = null,
    val briefOpen: Boolean = false,
    /** The brief is one line, its headline. Kept on this phone, so the next brief comes folded too. */
    val briefFolded: Boolean = false,
    /** A tap on the brief is on its way. */
    val briefBusy: Boolean = false,
    /** A tap did not reach HQ, or HQ's own reason a start cannot go ahead ([briefRefused]). */
    val briefFailed: Boolean = false,
    val briefRefused: String? = null,
    /** What the last tap on the brief did, shown in its place for a few seconds. */
    val briefReceipt: BriefReceiptState? = null,
    /** Client-side contextual ask or offer shown when no server offer or approval is active. */
    val localOffer: LocalOffer? = null,
    /** True after a reply completes in this session for the open thread; cleared on thread switch or new turn. */
    val replyCompletedInSession: Boolean = false,
    /** The agent sessions this chat watches, and whether their sheet is open. */
    val sessions: SessionsUi = SessionsUi(),
    /** Topics: the mixed list of the main chat, and the topic open as a page. Empty and null while topics are off. */
    val topics: TopicsUi = TopicsUi(),
    /** The job whose own chat is shown; null everywhere else. */
    val job: StreamMark? = null,
    /** What the owner chose for a message written while HQ replies: true for a job of its own, false to add it; null until they choose. */
    val besideChosen: Boolean? = null,
    /** Something in this chat waits for the owner's approval, so a message written now is most likely about that. */
    val asksOwner: Boolean = false,
) {
    /**
     * A message written now can be done beside the running reply: only in the main chat, and only as a fresh message of its own.
     * A reply to one message, an edit, an off-the-record message and one written inside a topic keep their old way.
     */
    val canBeside: Boolean get() = running && !earlier && job == null && threadId != null && topics.chat == null && topics.page == null &&
        editing == null && replyingTo == null && !offRecord && connected && !offline

    /** Send starts a job of its own. */
    val beside: Boolean get() = canBeside && (besideChosen ?: !asksOwner)

    /** A message by id, from the chat or from the page of the open topic (which can hold messages the chat's window does not). */
    fun findMessage(id: String): UiMessage? = messages.firstOrNull { it.id == id }
        ?: topics.page?.messages?.firstOrNull { it.id == id } ?: topics.chatPast?.messages?.firstOrNull { it.id == id }

    /** Applies [f] to every message held, in the chat and on the open topic page, so a star shows wherever the message is drawn. */
    fun mapMessages(f: (UiMessage) -> UiMessage): ChatUiState =
        copy(
            messages = messages.map(f),
            topics = topics.copy(page = topics.page?.let { p -> p.copy(messages = p.messages.map(f)) }, chatPast = topics.chatPast?.let { p -> p.copy(messages = p.messages.map(f)) }),
        )

    /** The newest message when it is a finished reply carrying an offer that is still open. */
    val offered: UiMessage? get() = messages.lastOrNull()?.takeIf { it.speaker == Speaker.Reply && it.offer != null && live == null && !failed }

    val running: Boolean get() = live != null
    /** Id of the newest saved message currently rendered in this chat, or null when none is rendered. */
    val newestRenderedId: String?
        get() = messages.lastOrNull { !it.id.startsWith("local-") && !it.sending && !it.queued }?.id
    /**
     * Offline or behind a running reply a new message waits on the phone and goes later, so Send stays on. An edit replaces what
     * is already saved, so it still needs HQ now and no reply running.
     */
    val canSend: Boolean get() = (draft.isNotBlank() || files.isNotEmpty()) && files.all { it.status == FileStatus.Ready } &&
        if (editing != null) connected && !running else connected || offline

    companion object {
        const val NEW_CHAT = "New chat"
    }
}
