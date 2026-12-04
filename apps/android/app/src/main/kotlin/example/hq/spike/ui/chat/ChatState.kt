package example.hq.spike.ui.chat

import example.hq.spike.data.ChatEvent
import example.hq.spike.data.Offer
import example.hq.spike.data.ToolStep
import example.hq.spike.ui.chat.blocks.Attachment
import example.hq.spike.ui.chat.blocks.Attachments
import example.hq.spike.ui.chat.blocks.Block
import example.hq.spike.ui.chat.blocks.ChartSpec
import java.time.Duration
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeParseException

enum class Speaker { User, Reply }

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
    /** When the server saved it; blank for a reply that just finished in this session. */
    val createdAt: String = "",
    val files: List<Attachment> = emptyList(),
    /** The owner asked this by voice. */
    val spoken: Boolean = false,
    val offer: Offer? = null,
    /** The answers this card offers as buttons, chosen at the source; a tap sends one as the reply to this card. */
    val quickReplies: List<String> = emptyList(),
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
) {
    companion object {
        /** A saved message: the attachment marker the server appends is split off into [files]. */
        fun saved(id: String, speaker: Speaker, content: String, tools: List<ToolStep> = emptyList(), createdAt: String = "", spoken: Boolean = false, offer: Offer? = null, clientId: String? = null, replyFiles: List<Attachment> = emptyList(), marks: Marks = Marks(), quickReplies: List<String> = emptyList()): UiMessage {
            // Only the user's own messages carry the marker; a model reply that contains one is just text.
            if (speaker != Speaker.User) return UiMessage(id, speaker, content, tools, createdAt = createdAt, files = replyFiles, offer = offer, quickReplies = quickReplies, clientId = clientId, replyTo = marks.replyTo, starred = marks.starred, offRecord = marks.offRecord)
            val (text, files) = Attachments.split(content)
            return UiMessage(id, speaker, text, tools, createdAt = createdAt, files = files, spoken = spoken, clientId = clientId, replyTo = marks.replyTo, starred = marks.starred, offRecord = marks.offRecord)
        }
    }
}

/** The message a search result opened at; [nonce] changes on each open so the same message can be asked for twice. */
data class Focus(val id: String, val nonce: Int = 0)

/** A saved message's marks as the server stored them. */
data class Marks(val replyTo: String? = null, val starred: Boolean = false, val offRecord: Boolean = false)

data class LiveStep(val step: ToolStep, val done: Boolean) {
    val id: String get() = step.id
    val line: StepLine get() = ToolWords.line(step)
}

/** The reply that is being written right now. */
data class LiveReply(val text: String = "", val steps: List<LiveStep> = emptyList()) {
    /** The step running now, said in the headline; null while HQ is only thinking. */
    val headline: StepLine? get() = steps.lastOrNull { !it.done }?.line
}

enum class Group(val label: String) { Today("Today"), Yesterday("Yesterday"), Week("Previous 7 days"), Older("Older") }

data class ChatRow(val id: String, val title: String, val subtitle: String, val group: Group, val running: Boolean, val unread: Boolean, val spoken: Boolean = false,
    /** Pinned on this phone; the chats sheet lists these first. */
    val pinned: Boolean = false,
    /** A message is typed in this chat and not sent; the sheet says "Draft". */
    val hasDraft: Boolean = false,
    /** Marked Private: search on this phone leaves it out unless the app is unlocked. */
    val isPrivate: Boolean = false,
)

data class ChatUiState(
    val threadId: String? = null,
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
    /** Goes up each time a link asks for the composer (hq://chat?compose=1); the field takes focus and the keyboard on every change. */
    val focusDraft: Int = 0,
    /** Goes up each time a message is sent from the composer, so the field clears focus and hides the keyboard. */
    val composerSent: Int = 0,
    /** Goes up each time a message is sent, so the conversation scrolls back to the newest item. */
    val scrollToBottom: Int = 0,
    /** The empty chat's chips from HQ (`GET /api/capabilities`); null until it answers. */
    val suggestions: List<Suggestion>? = null,
    val notice: Notice? = null,
    val chatsOpen: Boolean = false,
    val chats: List<ChatRow> = emptyList(),
    val chatSearch: String = "",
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
    /** The last pill HQ chose was removed: show none (not the fixed three) until the next refresh. */
    val pillsCleared: Boolean = false,
    /** False once HQ has no fewer or never route, so a pill's long-press menu is not offered. */
    val pillChoices: Boolean = true,
    /** Client-side contextual ask or offer shown when no server offer or approval is active. */
    val localOffer: LocalOffer? = null,
    /** True after a reply completes in this session for the open thread; cleared on thread switch or new turn. */
    val replyCompletedInSession: Boolean = false,
    /** The agent sessions this chat watches, and whether their sheet is open. */
    val sessions: SessionsUi = SessionsUi(),
    /** Reply id of a turn that ended in this session; follow-up chips show only for this id. */
    val finishedReplyId: String? = null,
    /** Reply id whose follow-up chips were dismissed by typing; keeps them hidden even if the draft is cleared. */
    val dismissedFollowUpId: String? = null,
) {
    /** The newest message when it is a finished reply carrying an offer that is still open. */
    val offered: UiMessage? get() = messages.lastOrNull()?.takeIf { it.speaker == Speaker.Reply && it.offer != null && live == null && !failed }

    val running: Boolean get() = live != null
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

/** A note or task attached to the next message. [ref] is the vault path of a note or the display id of a task. */
data class ContextRef(val kind: Kind, val ref: String, val label: String) {
    enum class Kind { Note, Task }
}

enum class FileStatus { Uploading, Ready, Failed }

/** Why a file chip failed; the words come from the catalogue. */
enum class FileError { TooBig, Empty, UploadFailed }

/** A file picked for the next message, from pick to upload result. [uri] stays so a failed upload can be tried again. */
data class PendingFile(
    val id: String,
    val uri: String,
    val name: String,
    val size: Long,
    val mime: String,
    val status: FileStatus,
    val error: FileError? = null,
    val uploaded: Attachment? = null,
) {
    /** A failed upload can be tried again; a file that is too big or empty cannot. */
    val retryable: Boolean get() = status == FileStatus.Failed && uploaded == null && error == FileError.UploadFailed
}

/** The note or task picker: what is typed and what matched. */
data class Picker(val kind: ContextRef.Kind, val query: String = "", val results: List<ContextRef> = emptyList(), val loading: Boolean = true)

sealed interface Page {
    data class SelectText(val text: String) : Page
    data class Chart(val spec: ChartSpec) : Page
    data class Table(val table: Block.Table, val caption: String) : Page
}

/** A note open in the sheet. [savedAge] is "just now", "3m ago" and so on when a reply in this chat wrote it, else null. */
data class NoteSheet(
    val path: String,
    val title: String,
    val trail: String,
    val body: String,
    val truncated: Boolean,
    val savedAge: String?,
    val pinned: Boolean = false,
    /** The note's hash when it was read, sent back with a save so HQ can tell it changed meanwhile. */
    val hash: String? = null,
    /** Who wrote this version (you, hq, import), `new` or `changed` until the owner has looked, the one line that says why it exists, and its front-matter tags. */
    val writtenBy: String = example.hq.spike.data.WRITTEN_BY_YOU,
    val review: String? = null,
    val why: String? = null,
    val tags: List<String> = emptyList(),
)

enum class ExportGroup(val label: String) { Document("Document"), Picture("Picture"), Tables("Tables in this note") }

/** The formats the web app offers, in the board's order, each with the plain words under it. [word] is how a message names the file ("Making your PDF"). */
enum class ExportFormat(val key: String, val label: String, val blurb: String, val ext: String, val group: ExportGroup, val word: String) {
    Pdf("pdf", "PDF document", "Best for printing and sending", ".pdf", ExportGroup.Document, "PDF"),
    Docx("docx", "Word document", "Opens in Word", ".docx", ExportGroup.Document, "Word document"),
    Html("html", "Web page", "Opens in a browser", ".html", ExportGroup.Document, "web page"),
    Markdown("md", "Markdown", "Plain text with the marks", ".md", ExportGroup.Document, "Markdown file"),
    Png("png", "Whole note as one image", "One tall picture", ".png", ExportGroup.Picture, "picture"),
    Svg("svg", "Sharp at any size", "A vector image", ".svg", ExportGroup.Picture, "image"),
    Xlsx("xlsx", "Excel workbook", "Opens in Excel", ".xlsx", ExportGroup.Tables, "Excel workbook"),
    Csv("csv", "CSV", "Opens in any spreadsheet", ".csv", ExportGroup.Tables, "CSV file"),
    Json("json", "JSON", "For programs", ".json", ExportGroup.Tables, "JSON file"),
}

data class ExportNote(val path: String, val title: String, val tables: Int)

/** Where an export stands: picking a format, being made on hq, ready to send or keep, or failed. */
sealed interface ExportState {
    val note: ExportNote

    data class Choosing(override val note: ExportNote) : ExportState
    data class Making(override val note: ExportNote, val format: ExportFormat) : ExportState
    data class Ready(override val note: ExportNote, val format: ExportFormat, val name: String, val mime: String, val file: String, val size: Long) : ExportState
    data class Failed(override val note: ExportNote, val format: ExportFormat, val reason: String) : ExportState
}

/** A line at the bottom of the screen, with an optional action word (Undo) and custom timeout. */
data class Notice(
    val text: String,
    val action: String? = null,
    val timeoutMs: Long? = null,
    /** For the star toast: the message whose star Undo takes off, and the word that opens the Shelf. */
    val undoStar: String? = null,
    val shelf: String? = null,
    /** For a note just saved from a message: the path the action word opens. */
    val openNote: String? = null,
)

/** Applies one server event to the open chat. Pure, so the rules can be tested without a phone. */
object ChatReducer {
    /** The server's newest page in place, keeping older pages already loaded when they join up, so a reload never moves someone reading them. */
    fun mergeLatest(current: List<UiMessage>, latest: List<UiMessage>, pageWasFull: Boolean): List<UiMessage> {
        val join = if (pageWasFull && latest.isNotEmpty()) current.indexOfFirst { it.id == latest.first().id } else -1
        return if (join > 0) current.take(join) + latest else latest
    }

    fun apply(state: ChatUiState, event: ChatEvent, pendingClientIds: Set<String>): ChatUiState = when (event) {
        is ChatEvent.TurnStart -> turnStart(state, event, pendingClientIds)
        is ChatEvent.Titled -> if (event.threadId == state.threadId) state.copy(title = event.title) else state
        is ChatEvent.Starred -> if (event.threadId == state.threadId) state.copy(messages = state.messages.map { if (it.id == event.messageId) it.copy(starred = event.starredAt != null) else it }) else state
        else -> if (event.threadOf() != null && event.threadOf() == state.threadId) reply(state, event) else state
    }

    private fun turnStart(state: ChatUiState, e: ChatEvent.TurnStart, pending: Set<String>): ChatUiState {
        val mine = e.clientId != null && e.clientId in pending
        val here = e.threadId != null && (e.threadId == state.threadId || (state.threadId == null && mine))
        if (!here) return state
        val saved = e.userMessage?.let { UiMessage.saved(it.id, Speaker.User, it.content, marks = Marks(it.replyTo, it.starredAt != null, it.offRecord)) }
        // An edit made in another tab or on another device replaced a question and what followed it.
        val base = if (!mine && e.replaceFrom != null) state.messages.takeWhile { it.id != e.replaceFrom } else state.messages
        val messages = when {
            // A message that waited on the phone may have left the list just before HQ's copy arrived: the saved copy is added then.
            mine && saved != null && base.none { it.id == e.clientId } -> if (base.none { it.id == saved.id }) base + saved else base
            mine && saved != null -> base.map { if (it.id == e.clientId) saved else it }.distinctBy { it.id }
            saved != null && base.none { it.id == saved.id } -> base + saved
            else -> base
        }
        return state.copy(threadId = e.threadId, messages = messages, live = LiveReply(), failed = false, finishedReplyId = null, replyCompletedInSession = false)
    }

    private fun reply(state: ChatUiState, event: ChatEvent): ChatUiState {
        // A turn_end with no turn running here is a message the server posted (a helper's update): the caller reloads the chat.
        if (event is ChatEvent.TurnEnd && state.live == null) return state
        val live = state.live ?: LiveReply()
        return when (event) {
            is ChatEvent.Text -> state.copy(live = live.copy(text = live.text + event.text))
            is ChatEvent.ToolStarted -> state.copy(
                live = live.copy(steps = live.steps + LiveStep(event.step, false)),
            )
            is ChatEvent.ToolFinished -> state.copy(
                live = live.copy(steps = live.steps.map { if (it.id == event.toolCallId) it.copy(done = true) else it }),
            )
            is ChatEvent.TurnEnd -> finish(state, live, event)
            is ChatEvent.Failed -> state.copy(failed = true)
            else -> state
        }
    }

    private fun finish(state: ChatUiState, live: LiveReply, e: ChatEvent.TurnEnd): ChatUiState {
        val steps = live.steps.map { it.step }
        val empty = live.text.isBlank() && steps.isEmpty()
        // HQ's reply to an off-the-record message is off the record too; the saved copy that replaces this one says so as well.
        val offRecord = state.messages.lastOrNull { it.speaker == Speaker.User }?.offRecord == true
        val message = UiMessage(e.messageId ?: "reply-${state.messages.size}", Speaker.Reply, live.text, steps, offRecord = offRecord)
        val added = !empty && state.messages.none { it.id == message.id }
        return state.copy(
            live = null,
            messages = if (added) state.messages + message else state.messages,
            failed = state.failed || (empty && !e.stopped),
            finishedReplyId = if (added) message.id else state.finishedReplyId,
            replyCompletedInSession = state.replyCompletedInSession || (!empty && !e.stopped),
        )
    }

    private fun ChatEvent.threadOf(): String? = when (this) {
        is ChatEvent.Text -> threadId
        is ChatEvent.Reasoning -> threadId
        is ChatEvent.ToolStarted -> threadId
        is ChatEvent.ToolProgress -> threadId
        is ChatEvent.ToolFinished -> threadId
        is ChatEvent.TurnEnd -> threadId
        is ChatEvent.Failed -> threadId
        else -> null
    }
}

/** Time words for the chats sheet. */
object ChatTime {
    fun group(updatedAt: String, now: Instant = Instant.now(), zone: ZoneId = ZoneId.systemDefault()): Group {
        val day = parse(updatedAt)?.atZone(zone)?.toLocalDate() ?: return Group.Older
        val today = now.atZone(zone).toLocalDate()
        return when {
            day == today -> Group.Today
            day == today.minusDays(1) -> Group.Yesterday
            day.isAfter(today.minusDays(WEEK_DAYS)) -> Group.Week
            else -> Group.Older
        }
    }

    fun age(updatedAt: String, now: Instant = Instant.now()): String {
        val then = parse(updatedAt) ?: return ""
        val minutes = Duration.between(then, now).toMinutes()
        return when {
            minutes < 1 -> "now"
            minutes < MINUTES_PER_HOUR -> "${minutes}m ago"
            else -> "${minutes / MINUTES_PER_HOUR}h ago"
        }
    }

    /** "just now", "3m ago", "2h ago", "yesterday", "4d ago"; blank when the time is not known. */
    fun since(at: String, now: Instant = Instant.now(), zone: ZoneId = ZoneId.systemDefault()): String {
        val then = parse(at) ?: return ""
        val minutes = Duration.between(then, now).toMinutes()
        return when {
            minutes < 1 -> "just now"
            minutes < MINUTES_PER_HOUR -> "${minutes}m ago"
            minutes < MINUTES_PER_HOUR * HOURS_PER_DAY -> "${minutes / MINUTES_PER_HOUR}h ago"
            then.atZone(zone).toLocalDate() == now.atZone(zone).toLocalDate().minusDays(1) -> "yesterday"
            else -> "${minutes / (MINUTES_PER_HOUR * HOURS_PER_DAY)}d ago"
        }
    }

    /** How long ago, for the status line: "<1m", "3m", "2h", "5d". */
    fun short(sinceMillis: Long, nowMillis: Long): String {
        val minutes = Duration.ofMillis((nowMillis - sinceMillis).coerceAtLeast(0)).toMinutes()
        return when {
            minutes < 1 -> "<1m"
            minutes < MINUTES_PER_HOUR -> "${minutes}m"
            minutes < MINUTES_PER_HOUR * HOURS_PER_DAY -> "${minutes / MINUTES_PER_HOUR}h"
            else -> "${minutes / (MINUTES_PER_HOUR * HOURS_PER_DAY)}d"
        }
    }

    /** The time of day a message was saved, as 14:28; blank when the time is not known. */
    fun clock(at: String, zone: ZoneId = ZoneId.systemDefault()): String =
        parse(at)?.atZone(zone)?.toLocalTime()?.format(java.time.format.DateTimeFormatter.ofPattern("HH:mm")).orEmpty()

    /** hq writes `+00:00`, not `Z`; Instant.parse takes only `Z` before Android 14, so the offset form is read instead. */
    private fun parse(value: String): Instant? = example.hq.spike.data.Instants.parse(value)

    private const val WEEK_DAYS = 7L
    private const val MINUTES_PER_HOUR = 60L
    private const val HOURS_PER_DAY = 24L
}

/** The server strips a leading `<hq-context>` block from the saved copy; the model still reads it. */
internal fun withContext(text: String, items: List<ContextRef>): String {
    if (items.isEmpty()) return text
    val list = items.joinToString("; ") { if (it.kind == ContextRef.Kind.Note) "note ${it.ref}" else "task ${it.ref} (${it.label})" }
    return "<hq-context>The user attached these. Read each one before you answer: $list</hq-context>\n\n$text"
}

/** There are no slash commands: `/clear` and `/topic` went with New chat, since HQ keeps one long chat. Typing either is told so. */
object SlashCommands {
    data class Command(val name: String, val args: String?)

    private val Retired = setOf("/clear", "/topic")

    val All = emptyList<Triple<String, String, String>>()

    fun parse(input: String): Command? {
        val t = input.trim()
        if (!t.startsWith("/")) return null
        val space = t.indexOf(' ')
        val name = (if (space < 0) t else t.substring(0, space)).lowercase()
        val args = if (space < 0) null else t.substring(space + 1).trim().ifEmpty { null }
        return if (name in Retired) Command(name, args) else null
    }

    /** The commands to offer while the field starts with a slash and no space has been typed yet. */
    fun matching(draft: String): List<Triple<String, String, String>> =
        if (!draft.startsWith("/") || draft.contains(' ') || draft.contains('\n')) emptyList() else All.filter { it.first.startsWith(draft.lowercase()) }
}
