package example.hq.spike.ui.chat

import android.Manifest
import android.app.Application
import android.app.NotificationManager
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import androidx.core.content.FileProvider
import java.io.File
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import example.hq.spike.AlertPoster
import example.hq.spike.NoticeWords
import example.hq.spike.data.ChatEvent
import example.hq.spike.data.ChatOutbox
import example.hq.spike.data.HqClient
import example.hq.spike.data.messageWindow
import example.hq.spike.R
import org.json.JSONException
import org.json.JSONObject
import example.hq.spike.data.HqServices
import example.hq.spike.update.AppVisibility
import example.hq.spike.ui.shell.ClientRestore
import example.hq.spike.ui.shell.Undo
import example.hq.spike.ui.shell.UndoKind
import example.hq.spike.data.Connection
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.NoteNotFound
import example.hq.spike.data.SendMarks
import example.hq.spike.data.StoredMessage
import example.hq.spike.ui.chat.blocks.Attachment
import example.hq.spike.ui.chat.blocks.Attachments
import example.hq.spike.ui.chat.blocks.Block
import example.hq.spike.ui.chat.blocks.ChartSpec
import example.hq.spike.ui.chat.blocks.NoteRefs
import example.hq.spike.ui.chat.blocks.StepCards
import java.util.UUID
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import example.hq.spike.data.createNote
import example.hq.spike.data.note
import example.hq.spike.data.download
import example.hq.spike.data.pinned
import example.hq.spike.data.setPinned
import example.hq.spike.data.watchedSessions
import example.hq.spike.data.setSessionDrive
import example.hq.spike.data.unwatchSession

/** Everything the chat screen can ask for. A plain bag of functions, so the screen can also be drawn from a fixed state. */
class ChatActions(
    val onDraft: (String) -> Unit = {},
    val onSend: () -> Unit = {},
    val onRetrySend: (String) -> Unit = {},
    /** Removes a message still waiting on the phone to be sent. */
    val onRemoveQueued: (String) -> Unit = {},
    val onFollowUp: (String) -> Unit = {},
    /** A quick-reply button on a card: the card's id and the text to send as the reply to it. */
    val onQuickReply: (String, String) -> Unit = { _, _ -> },
    /** Something else on a card: the field opens on that card. */
    val onQuickOther: (String) -> Unit = {},
    /** A tap on what HQ says is pending sends its request; the cross and the tick tell HQ and hide it. */
    val onNowPick: (NowSuggestion) -> Unit = {},
    val onNowAnswer: (NowSuggestion, String) -> Unit = { _, _ -> },
    val onStop: () -> Unit = {},
    val onRetry: () -> Unit = {},
    /** The way back to the main chat from an earlier one. */
    val onBackToMain: () -> Unit = {},
    val onOpenChats: () -> Unit = {},
    val onCloseChats: () -> Unit = {},
    val onNewChat: () -> Unit = {},
    val onOpenChat: (String) -> Unit = {},
    val onSearchChats: (String) -> Unit = {},
    val onArchive: (String) -> Unit = {},
    val onUndo: () -> Unit = {},
    val onDismissNotice: () -> Unit = {},
    val onNotice: (String) -> Unit = {},
    val onOpenNote: (String) -> Unit = {},
    val onCloseNote: () -> Unit = {},
    val onAskAboutNote: (String) -> Unit = {},
    val onOpenChart: (ChartSpec) -> Unit = {},
    val onOpenTable: (Block.Table) -> Unit = {},
    val onClosePage: () -> Unit = {},
    val onOpenFile: (Attachment) -> Unit = {},
    val onExportFile: (Attachment, String) -> Unit = { _, _ -> },
    val onRemoveContext: (ContextRef) -> Unit = {},
    val onOpenAdd: () -> Unit = {},
    val onCloseAdd: () -> Unit = {},
    val onPickKind: (ContextRef.Kind) -> Unit = {},
    val onPickerQuery: (String) -> Unit = {},
    val onClosePicker: () -> Unit = {},
    val onChoose: (ContextRef) -> Unit = {},
    val onFiles: (List<Uri>) -> Unit = {},
    val onRetryFile: (String) -> Unit = {},
    val onRemoveFile: (String) -> Unit = {},
    val onLongPress: (String) -> Unit = {},
    val onCloseSheet: () -> Unit = {},
    val onSelectText: (String) -> Unit = {},
    val onRegenerate: (String) -> Unit = {},
    val onEditResend: (String) -> Unit = {},
    val onCancelEdit: () -> Unit = {},
    val onLoadOlder: () -> Unit = {},
    /** The bottom of an old place was reached: the next stretch is added. */
    val onLoadNewer: () -> Unit = {},
    /** Back to the newest messages after a search result opened an old place. */
    val onToLatest: () -> Unit = {},
    val onSlash: (String) -> Unit = {},
    val onNoteMenu: (Boolean) -> Unit = {},
    val onTogglePin: () -> Unit = {},
    val onExport: () -> Unit = {},
    val onExportFormat: (ExportFormat) -> Unit = {},
    val onExportClose: () -> Unit = {},
    val onExportAgain: () -> Unit = {},
    /** Answers the offer in the slot above the composer: the reply's id, and Yes, Not now or Later. */
    val onOffer: (String, OfferAnswer) -> Unit = { _, _ -> },
    val onScheduleOffer: (String, Long) -> Unit = { _, _ -> },
    /** "Fewer like this" and "Never show this" on a pill, by HQ's capability id. */
    val onFewer: (String) -> Unit = {},
    val onNever: (String) -> Unit = {},
    /** Pins or unpins a chat in the chats sheet; the pins live on this phone only. */
    val onPinChat: (String) -> Unit = {},
    val onOpenSessions: () -> Unit = {},
    val onCloseSessions: () -> Unit = {},
    /** Reads the watched agents once, without opening the sheet: the Helpers pane in Needs you asks for it when it shows. */
    val onRefreshSessions: () -> Unit = {},
    /** Turns Drive on or off for a watched session, by its id. */
    val onSessionDrive: (String, Boolean) -> Unit = { _, _ -> },
    val onStopWatching: (String) -> Unit = {},
    val onLocalOfferAnswer: (LocalOfferKind, Boolean) -> Unit = { _, _ -> },
    /** Swipe or Reply on a message: the next send answers it. */
    val onReply: (String) -> Unit = {},
    val onCancelReply: () -> Unit = {},
    val onToggleOffRecord: () -> Unit = {},
    /** Stars a message for the Shelf, or takes the star off, by its id. */
    val onStar: (String) -> Unit = {},
    /** "This message" sheet: keep the message as a note in the Vault, or start a task from it. */
    val onSaveToVault: (String) -> Unit = {},
    val onMakeTask: (String) -> Unit = {},
    /** Opens or closes the "What HQ used" sheet of a reply, by its id. */
    val onUsed: (String) -> Unit = {},
    val onCloseUsed: () -> Unit = {},
    /** The Shelf: the starred messages, in the Vault. */
    val onOpenShelf: () -> Unit = {},
    /** A web page HQ read, opened in the browser. */
    val onOpenLink: (String) -> Unit = {},
    /** A question typed on a note's page: the note's path and title, then the words. It goes to the thread in use. */
    val onAskNote: (String, String, String) -> Unit = { _, _, _ -> },
)

class ChatViewModel(app: Application) : AndroidViewModel(app) {
    private val services = HqServices.get(app)
    private val client = services.client
    private val drafts = app.getSharedPreferences(DRAFT_PREFS, Context.MODE_PRIVATE)
    private val pins = app.getSharedPreferences(PIN_PREFS, Context.MODE_PRIVATE)
    private val starToasts = StarToastCount(app.getSharedPreferences(StarToastCount.PREFS, Context.MODE_PRIVATE))
    private var resultTimer: Job? = null
    private val _state = MutableStateFlow(ChatUiState())
    val state: StateFlow<ChatUiState> = _state

    /** Client ids of the questions this phone sent, so their saved copies can replace the local ones. */
    private val pending = mutableSetOf<String>()

    /** What was attached to each question in flight, so a send that fails puts the chips back. */
    private val sentContexts = mutableMapOf<String, List<ContextRef>>()
    private val sentFiles = mutableMapOf<String, List<PendingFile>>()
    private val composer = ComposerController(app, client, _state, viewModelScope)
    private val exporter = NoteExporter(app, client, viewModelScope)
    private var loadingOlder = false
    private var loadingNewer = false
    private var focusCount = 0
    private class LastQuestion(val threadId: String?, val text: String, val files: List<Attachment>, val contexts: List<ContextRef>)
    private var lastQuestion: LastQuestion? = null
    private val sentReplace = mutableMapOf<String, String>()
    /** The marks each question in flight was sent with, so Try again sends it the same way. */
    private val sentMarks = mutableMapOf<String, SendMarks>()
    private val outbox = services.chatOutbox

    /** Waiting messages the owner removed, so their bubble goes instead of turning into a send. */
    private val removedQueued = mutableSetOf<String>()
    private var archiving: Pair<String, Job>? = null
    private var frozen = false
    var onLocalOfferAccepted: (LocalOfferKind) -> Unit = {}
    /** Set by the shell: where the Shelf opens. */
    var onOpenShelf: () -> Unit = {}
    var isGithubConnected: () -> Boolean = { false }

    val actions = ChatActions(
        onDraft = ::setDraft, onSend = ::send, onRetrySend = ::retrySend, onRemoveQueued = ::removeQueued, onFollowUp = ::followUp, onQuickReply = ::quickReply, onQuickOther = ::replyTo, onNowPick = ::pickNow, onNowAnswer = ::answerNow, onStop = ::stop, onRetry = ::retry,
        onBackToMain = ::backToMain, onOpenChats = ::openChats, onCloseChats = { _state.update { it.copy(chatsOpen = false) } }, onNewChat = { newChat() },
        onOpenChat = ::openThread, onSearchChats = { q -> _state.update { it.copy(chatSearch = q) } },
        onArchive = ::archive, onUndo = ::noticeAction, onDismissNotice = { commitArchive(); _state.update { it.copy(notice = null) } },
        onNotice = { text -> _state.update { it.copy(notice = Notice(text)) } },
        onOpenNote = ::openNote, onCloseNote = { _state.update { it.copy(note = null) } }, onAskAboutNote = ::askAbout,
        onOpenChart = { spec -> _state.update { it.copy(page = Page.Chart(spec)) } }, onOpenTable = ::openTable,
        onClosePage = { _state.update { it.copy(page = null) } }, onOpenFile = ::openFile, onExportFile = ::exportFile,
        onRemoveContext = composer::removeContext,
        onOpenAdd = composer::openAdd, onCloseAdd = composer::closeAdd, onPickKind = composer::openPicker, onPickerQuery = composer::queryPicker,
        onClosePicker = composer::closePicker, onChoose = composer::choose, onFiles = composer::addFiles, onRetryFile = composer::retry,
        onRemoveFile = composer::removeFile, onLongPress = { id -> _state.update { it.copy(pressed = id) } },
        onCloseSheet = { _state.update { it.copy(pressed = null) } }, onSelectText = { text -> _state.update { it.copy(pressed = null, page = Page.SelectText(text)) } },
        onRegenerate = ::regenerate, onEditResend = ::editResend, onCancelEdit = { _state.update { s -> s.copy(editing = null, draft = "", files = s.files.filter { it.uri.isNotEmpty() }) } },
        onNoteMenu = { open -> _state.update { it.copy(noteMenu = open) } }, onTogglePin = ::togglePin,
        onExport = { _state.value.note?.let { n -> _state.update { it.copy(noteMenu = false) }; exporter.choose(n.path, n.title, n.body) } }, onExportFormat = exporter::start, onExportClose = exporter::close, onExportAgain = exporter::again,
        onLoadOlder = ::loadOlder, onLoadNewer = ::loadNewer, onToLatest = { viewModelScope.launch { toLatest() } }, onOffer = ::answerOffer, onScheduleOffer = ::scheduleOffer, onFewer = { id -> tellHq(id, "fewer", R.string.chat_pill_fewer_done) }, onNever = { id -> tellHq(id, "never", R.string.chat_pill_never_done) },
        onPinChat = ::pinChat,
        onOpenSessions = ::openSessions, onCloseSessions = ::closeSessions, onRefreshSessions = ::refreshSessionsOnce, onSessionDrive = ::setSessionDrive, onStopWatching = ::stopWatching,
        onSlash = { name -> setDraft(if (name == "/topic") "/topic " else name) },
        onLocalOfferAnswer = ::answerLocalOffer,
        onReply = ::replyTo, onCancelReply = { _state.update { it.copy(replyingTo = null) } },
        onToggleOffRecord = { _state.update { it.copy(offRecord = !it.offRecord) } }, onStar = ::star,
        onSaveToVault = ::saveToVault, onMakeTask = ::makeTask, onUsed = { id -> _state.update { it.copy(pressed = null, used = id) } },
        onCloseUsed = { _state.update { it.copy(used = null) } }, onOpenShelf = { _state.update { it.copy(notice = null) }; onOpenShelf() }, onOpenLink = ::openLink,
        onAskNote = ::askAboutNote,
    )

    init {
        viewModelScope.launch { exporter.state.collect { e -> _state.update { it.copy(export = e) } } }
        viewModelScope.launch { services.connection.events.collect { if (!frozen) handle(it) } }
        viewModelScope.launch {
            services.connection.connected.collect { c ->
                if (frozen) return@collect
                _state.update {
                    val msgs = if (c) it.messages else MessageSendState.failInFlight(it.messages)
                    it.copy(connected = c, offlineSince = if (c) null else it.offlineSince ?: System.currentTimeMillis(), messages = msgs)
                }
                if (c) reconcile()
            }
        }
        viewModelScope.launch {
            kotlinx.coroutines.flow.combine(outbox.entries, services.status) { _, st -> st is Connection.Offline }.collect { off ->
                if (frozen) return@collect
                _state.update { it.copy(offline = off) }
                mergeQueued()
            }
        }
        // hq may still be starting when the app opens; open the latest chat the first time it answers.
        viewModelScope.launch { services.status.collect { if (it == Connection.Connected && !frozen) openLatest() } }
    }

    /** Draws a fixed state and stops listening to hq, for checking the screen against the design on a phone with no hq. */
    fun freeze(fixed: ChatUiState) {
        frozen = true
        _state.value = fixed
    }

    private fun handle(event: ChatEvent) {
        // Opened part way back from a search result: live frames would land in the middle of old messages, so they wait for the latest.
        if (!heldWhileAway(event)) _state.update { ChatReducer.apply(it, event, pending) }
        if (CalendarAsk.isCalendarEvent(event)) maybeOfferCalendar()
        when (event) {
            // A message that waited on the phone stays in the outbox, which keeps HQ's reason or sends it after the reply.
            is ChatEvent.Rejected -> if (event.clientId in pending && outbox.all().none { it.clientId == event.clientId }) rejectSend(event.clientId!!, event.reason)
            is ChatEvent.TurnStart -> {
                event.clientId?.let { cid ->
                    pending -= cid
                    sentContexts.remove(cid); sentFiles.remove(cid); sentReplace.remove(cid); sentMarks.remove(cid)
                }
                // A first message was sent before its chat had an id; Retry finds it by that id.
                lastQuestion = lastQuestion?.let { q -> if (q.threadId == null && event.threadId != null && event.clientId != null) LastQuestion(event.threadId, q.text, q.files, q.contexts) else q }
            }
            is ChatEvent.TurnEnd -> {
                if (event.threadId == _state.value.threadId) viewModelScope.launch {
                    // The live copy has tool arguments cut at 4000 characters and no ids; the saved one is whole.
                    event.threadId?.let { loadMessages(it) }
                    refreshChats()
                    refreshNow()
                    maybeOfferMessaging(threadMatches = true, stopped = event.stopped)
                }
            }
            // HQ decided this reply is worth an alert: it heard that no device shows the chat, folded a burst, and ignored helper turns.
            is ChatEvent.ReplyNotice -> showReplyNotice(event)
            // A turn_end may be among the frames that were lost, so the running state is checked as after a reconnect.
            is ChatEvent.Lagged -> viewModelScope.launch { reconcile() }
            // HQ already had a message that waited here: its saved copy is read in its place.
            is ChatEvent.Duplicate -> event.threadId?.takeIf { it == _state.value.threadId }?.let { id -> viewModelScope.launch { loadMessages(id) } }
            is ChatEvent.SessionsChanged -> event.threadId?.takeIf { it == _state.value.threadId }?.let { id -> viewModelScope.launch { refreshSessions(id) } }
            else -> {}
        }
    }

    /** True for a frame of the reply being written in the open chat while it is showing an old place. */
    private fun heldWhileAway(event: ChatEvent): Boolean {
        val s = _state.value
        if (!s.hasNewer) return false
        val thread = when (event) {
            is ChatEvent.TurnStart -> event.threadId
            is ChatEvent.Text -> event.threadId
            is ChatEvent.Reasoning -> event.threadId
            is ChatEvent.ToolStarted -> event.threadId
            is ChatEvent.ToolProgress -> event.threadId
            is ChatEvent.ToolFinished -> event.threadId
            is ChatEvent.TurnEnd -> event.threadId
            is ChatEvent.Failed -> event.threadId
            else -> return false
        }
        return thread == s.threadId
    }

    /** After a reconnect: a reply we think is still running may have finished while the socket was down. */
    private suspend fun reconcile() {
        val s = _state.value
        val id = s.threadId ?: return
        val running = try { client.threads().running } catch (e: HqUnavailable) { return }
        if (s.live != null && id !in running) _state.update { it.copy(live = null) }
        loadMessages(id)
    }

    private fun setDraft(text: String) {
        _state.update { FollowUpChips.onDraftChanged(it, text) }
        drafts.edit().putString(draftKey(_state.value.threadId), text).apply()
    }

    /** Text that came from outside (the share sheet): added after what is already typed, never over it. */
    fun addToDraft(text: String) {
        setDraft(draftWith(_state.value.draft, text))
    }

    private fun send() {
        val s = _state.value
        if (s.editing == null && s.files.isEmpty()) SlashCommands.parse(s.draft)?.let { return runSlash(it) }
        // hq swallows exactly this text and never answers, which would leave the message "sending" for good.
        if (s.draft.trim() == "/reset") return _state.update { it.copy(notice = Notice(getApplication<Application>().getString(R.string.chat_slash_unknown))) }
        submit(s.draft.trim(), replaceFrom = s.editing)
    }

    /** [files] and [contexts] default to what is attached now; a retry or a regenerate passes what the question had. */
    private fun submit(text: String, replaceFrom: String?, files: List<Attachment>? = null, contexts: List<ContextRef>? = null, replyTo: String? = null) {
        val s = _state.value
        // A retry or a regenerate re-asks an old question and must leave what is being typed alone.
        val fromComposer = files == null && contexts == null
        val sendFiles = files ?: s.files.mapNotNull { it.uploaded }
        val sendContexts = contexts ?: s.contexts
        if (text.isBlank() && sendFiles.isEmpty()) return
        // Viewing an old place: go to the latest first, so the reply never lands out of sight.
        if (s.hasNewer && replaceFrom == null) {
            viewModelScope.launch { if (toLatest()) submit(text, null, files, contexts, replyTo) }
            return
        }
        val clientId = "local-${UUID.randomUUID()}"
        // An edit, a retry or a regenerate keeps the replaced message's marks on the server; a new message takes the composer's.
        val marks = if (replaceFrom != null) SendMarks() else SendMarks(replyTo ?: s.replyingTo.takeIf { fromComposer }, s.offRecord)
        // Offline, behind a running reply, or behind messages already waiting in this chat: it waits on the phone, in order.
        val waitingHere = outbox.all().any { it.threadId == s.threadId }
        if (replaceFrom == null && (s.offline || s.running || waitingHere)) {
            // The outbox keeps plain words only. An off-the-record message must never go out as an ordinary one, so it stays in the composer.
            if (marks.offRecord) return _state.update { it.copy(notice = Notice(getApplication<Application>().getString(R.string.chat_off_record_waits))) }
            if (marks.replyTo == null) return queue(clientId, text, sendFiles, sendContexts, fromComposer)
        }
        if (!s.connected || s.running) return
        pending += clientId
        lastQuestion = LastQuestion(s.threadId, text, sendFiles, sendContexts)
        val kept = if (replaceFrom == null) s.messages else s.messages.takeWhile { it.id != replaceFrom }
        if (fromComposer) { sentContexts[clientId] = sendContexts; sentFiles[clientId] = s.files }
        if (replaceFrom != null) sentReplace[clientId] = replaceFrom
        sentMarks[clientId] = marks
        val replaced = replaceFrom?.let { id -> s.messages.firstOrNull { it.id == id } }
        _state.update {
            val sent = it.copy(
                messages = kept + UiMessage(clientId, Speaker.User, text, sending = true, files = sendFiles, replyTo = marks.replyTo ?: replaced?.replyTo, offRecord = marks.offRecord || replaced?.offRecord == true),
                failed = false,
                editing = null,
                offerResult = null,
                hasNewer = false,
                focus = null,
                scrollToBottom = it.scrollToBottom + 1,
                composerSent = if (fromComposer) it.composerSent + 1 else it.composerSent,
            )
            if (fromComposer) sent.copy(draft = "", contexts = emptyList(), files = emptyList(), replyingTo = null) else sent
        }
        if (fromComposer) drafts.edit().remove(draftKey(s.threadId)).apply()
        if (!services.connection.sendChat(withContext(text, sendContexts), s.threadId, clientId, replaceFrom, sendFiles, marks = marks)) markNotSent(clientId)
        else if (fromComposer) maybeOfferRepo(text)
    }

    private fun queue(clientId: String, text: String, files: List<Attachment>, contexts: List<ContextRef>, fromComposer: Boolean) {
        val s = _state.value
        val entry = ChatOutbox.Entry(clientId, s.threadId, withContext(text, contexts), text, files, System.currentTimeMillis())
        if (outbox.add(entry) == ChatOutbox.Added.Full) {
            _state.update { it.copy(notice = Notice(getApplication<Application>().getString(R.string.chat_outbox_full))) }
            return
        }
        pending += clientId
        _state.update {
            val sent = it.copy(failed = false, offerResult = null, scrollToBottom = it.scrollToBottom + 1, composerSent = if (fromComposer) it.composerSent + 1 else it.composerSent)
            if (fromComposer) sent.copy(draft = "", contexts = emptyList(), files = emptyList()) else sent
        }
        if (fromComposer) drafts.edit().remove(draftKey(s.threadId)).apply()
        mergeQueued()
        services.chatSender.pump()
    }

    /** Draws this chat's waiting messages at the end of the conversation, as the outbox holds them now. */
    private fun mergeQueued() {
        if (frozen) return
        val now = System.currentTimeMillis()
        _state.update { st ->
            val waiting = outbox.all().filter { it.threadId == st.threadId }.map { e ->
                pending += e.clientId
                UiMessage(e.clientId, Speaker.User, e.text, files = e.files, queued = true, refused = e.failure, waited = e.waited(now))
            }
            st.copy(messages = MessageSendState.withQueued(st.messages, waiting, removedQueued))
        }
    }

    private fun removeQueued(clientId: String) {
        removedQueued += clientId
        pending -= clientId
        outbox.remove(clientId)
        mergeQueued()
    }

    /**
     * A quick-reply button sends its text as the reply to its card. While a reply runs or HQ cannot be reached the text goes into
     * the field on that card instead, so the tap is never lost.
     */
    private fun quickReply(cardId: String, text: String) {
        val s = _state.value
        if (s.messages.none { it.id == cardId && !it.id.startsWith("local-") }) return
        if (s.connected && !s.running && !s.offline) submit(text, replaceFrom = null, files = emptyList(), contexts = emptyList(), replyTo = cardId)
        else _state.update { it.copy(replyingTo = cardId, draft = text, editing = null, focusDraft = it.focusDraft + 1) }
    }

    private fun followUp(text: String) {
        submit(text, replaceFrom = null, files = emptyList(), contexts = emptyList())
    }

    /** A tap on a "now" pill: HQ is told, the pill goes, and its request is sent as the person's own message. */
    private fun pickNow(s: NowSuggestion) {
        answerNow(s, NowSuggestions.TAPPED)
        followUp(s.prompt)
    }

    /** The pill leaves the screen at once. HQ is told so it stays away; if it cannot be told, the pill is simply gone for now. */
    private fun answerNow(s: NowSuggestion, answer: String) {
        _state.update { it.copy(now = NowSuggestions.without(it.now, s.key)) }
        viewModelScope.launch {
            try {
                client.postJson("/api/suggestions/now/answer", org.json.JSONObject().put("key", s.key).put("kind", s.kind).put("answer", answer))
            } catch (e: Exception) {
                android.util.Log.w("ChatViewModel", "could not tell HQ about a now suggestion", e)
            }
        }
    }

    /** What is pending right now, from HQ. Keeps the last answer when HQ is not reachable, and shows none from an HQ without the route. */
    private suspend fun refreshNow() {
        val picked = try { client.nowSuggestions() } catch (e: HqUnavailable) { return }
        _state.update { it.copy(now = picked) }
    }

    /** Marks a sent message as Not sent so the user can tap Try again with the same client id. */
    private fun markNotSent(clientId: String, reason: String? = null) {
        _state.update { s ->
            s.copy(
                messages = s.messages.map { if (it.id == clientId) it.copy(sending = false, notSent = true) else it },
                notice = reason?.takeIf { it.isNotBlank() }?.let { Notice(it) } ?: s.notice,
            )
        }
    }

    /** Marks a rejected send as Not sent and reloads the thread when it had truncated a tail for edit/regenerate. */
    private fun rejectSend(clientId: String, reason: String) {
        markNotSent(clientId, reason)
        val replaced = sentReplace.remove(clientId)
        val tid = _state.value.threadId
        if (MessageSendState.shouldReloadOnReject(replaced, tid)) {
            viewModelScope.launch { loadMessages(tid!!) }
        }
    }

    private fun retrySend(messageId: String) {
        // A waiting message HQ refused, or one held for 24 hours: it goes with the next send, same client id.
        if (outbox.all().any { it.clientId == messageId }) {
            outbox.retry(messageId)
            services.chatSender.nudge()
            return
        }
        val s = _state.value
        val (updated, msg) = MessageSendState.beginRetry(s.messages, messageId)
        if (msg == null) return
        pending += messageId
        val contexts = sentContexts[messageId].orEmpty()
        val files = sentFiles[messageId]?.mapNotNull { it.uploaded } ?: msg.files
        val replaceFrom = sentReplace[messageId]
        _state.update { it.copy(messages = updated) }
        val sent = services.connection.sendChat(withContext(msg.text, contexts), s.threadId ?: mainThreadId, messageId, replaceFrom, files, marks = sentMarks[messageId] ?: SendMarks(msg.replyTo, msg.offRecord))
        if (!sent) markNotSent(messageId)
    }

    /** `/clear` and `/topic` are gone with New chat: the draft stays, and the line says why nothing happened. */
    private fun runSlash(@Suppress("UNUSED_PARAMETER") cmd: SlashCommands.Command) {
        val app = getApplication<Application>()
        _state.update { it.copy(notice = Notice(app.getString(R.string.chat_slash_unknown))) }
    }

    /** Runs the last question again; only the last reply can be replaced, since the server drops what came after. */
    private fun regenerate(replyId: String) {
        val s = _state.value
        val i = s.messages.indexOfFirst { it.id == replyId }
        val question = s.messages.getOrNull(i - 1)?.takeIf { it.speaker == Speaker.User }
        if (question == null || i != s.messages.lastIndex) {
            _state.update { it.copy(pressed = null, notice = Notice("Only the last reply can be run again.")) }
            return
        }
        _state.update { it.copy(pressed = null) }
        submit(question.text, replaceFrom = question.id, files = question.files, contexts = emptyList())
    }

    /** Puts a saved question back in the field; sending it replaces that question and everything after it. */
    private fun editResend(id: String) {
        val m = _state.value.messages.firstOrNull { it.id == id && it.speaker == Speaker.User } ?: return
        val files = m.files.map { PendingFile(UUID.randomUUID().toString(), "", it.name, it.size, it.mime, FileStatus.Ready, uploaded = it) }
        _state.update { it.copy(pressed = null, draft = m.text, editing = m.id, files = files, replyingTo = null) }
    }

    /** The next send answers [id]; the field takes focus. */
    private fun replyTo(id: String) {
        if (_state.value.messages.none { it.id == id && !it.id.startsWith("local-") }) return
        _state.update { it.copy(pressed = null, replyingTo = id, editing = null, focusDraft = it.focusDraft + 1) }
    }

    /** Stars a message at once and asks HQ; if HQ does not take it, the star goes back and a notice says so. */
    private fun star(id: String) {
        val s = _state.value
        val tid = s.threadId ?: return
        val m = s.messages.firstOrNull { it.id == id } ?: return
        val want = !m.starred
        fun mark(on: Boolean) = _state.update { st -> st.copy(messages = st.messages.map { if (it.id == id) it.copy(starred = on) else it }) }
        _state.update { it.copy(pressed = null) }
        mark(want)
        viewModelScope.launch {
            try {
                client.star(tid, id, want)
                // For the first few stars on this phone, say where it went and how to find it again.
                if (StarToast.shows(starToasts.shown(), want)) {
                    starToasts.record()
                    val app = getApplication<Application>()
                    _state.update { it.copy(notice = Notice(app.getString(R.string.chat_star_saved), action = app.getString(R.string.undo), undoStar = id, shelf = app.getString(R.string.chat_star_open_shelf))) }
                }
            } catch (e: HqUnavailable) {
                mark(!want)
                _state.update { it.copy(notice = Notice(getApplication<Application>().getString(R.string.chat_star_failed))) }
            }
        }
    }

    /** The word at the end of the line at the bottom: Undo for an archived chat or a star, Open for a note just saved. */
    private fun noticeAction() {
        val notice = _state.value.notice
        when {
            notice?.undoStar != null -> {
                _state.update { it.copy(notice = null) }
                // Only a message that is still starred is un-starred; one the person already took off is left alone.
                if (_state.value.messages.firstOrNull { it.id == notice.undoStar }?.starred == true) star(notice.undoStar)
            }
            notice?.openNote != null -> {
                _state.update { it.copy(notice = null) }
                openNote(notice.openNote)
            }
            else -> undoArchive()
        }
    }

    /** Keeps a message as a note in the Vault, named from its first heading or sentence; pressing it twice lands on the same note. */
    private fun saveToVault(id: String) {
        val m = _state.value.messages.firstOrNull { it.id == id } ?: return
        _state.update { it.copy(pressed = null) }
        val app = getApplication<Application>()
        viewModelScope.launch {
            try {
                val title = ReplyText.title(m.text).ifBlank { app.getString(R.string.chat_save_default_title) }
                val path = client.createNote(ReplyText.SAVE_FOLDER, title, m.text, "chat-$id")
                _state.update { it.copy(notice = Notice(app.getString(R.string.chat_saved_vault), action = app.getString(R.string.chat_saved_open), openNote = path)) }
            } catch (e: HqUnavailable) {
                _state.update { it.copy(notice = Notice(app.getString(R.string.chat_save_vault_failed))) }
            }
        }
    }

    /** Puts a request to make a task from the message in the field, for the person to read, change and send. */
    private fun makeTask(id: String) {
        val m = _state.value.messages.firstOrNull { it.id == id } ?: return
        val app = getApplication<Application>()
        val title = ReplyText.title(m.text).ifBlank { app.getString(R.string.chat_save_default_title) }
        _state.update { it.copy(pressed = null) }
        setDraft(app.getString(R.string.chat_make_task_draft, title))
    }

    /** Opens a web page a reply read in the browser. */
    private fun openLink(url: String) {
        val app = getApplication<Application>()
        try {
            app.startActivity(Intent(Intent.ACTION_VIEW, android.net.Uri.parse(url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        } catch (e: ActivityNotFoundException) {
            _state.update { it.copy(notice = Notice(app.getString(R.string.chat_used_no_browser))) }
        }
    }

    private fun loadOlder() {
        val s = _state.value
        val tid = s.threadId ?: return
        val oldest = s.messages.firstOrNull { !it.id.startsWith("local-") } ?: return
        if (!s.hasOlder || loadingOlder) return
        loadingOlder = true
        viewModelScope.launch {
            try {
                val page = client.messages(tid, before = oldest.id)
                val older = page.sortedBy { it.createdAt }.map(::toUi)
                _state.update { if (it.threadId == tid) it.copy(messages = older + it.messages, hasOlder = page.size >= HqClient.MESSAGE_PAGE) else it }
            } catch (e: HqUnavailable) {
                // The next time the top is reached it tries again.
            } finally {
                loadingOlder = false
            }
        }
    }

    /**
     * Opens a chat at one message, for a search result: the stretch around it is shown, the list scrolls to it, and the way back to the
     * latest stays one tap away. The main chat stays the main chat; a result in an earlier chat opens there, with the bar back to main.
     */
    fun openAt(threadId: String, messageId: String) {
        viewModelScope.launch {
            val w = try { client.messageWindow(threadId, messageId, WINDOW_SPAN, WINDOW_SPAN) } catch (e: HqUnavailable) {
                // A 423 shows the lock screen on its own (the client does it); a message that was rewound away is gone.
                val line = if (e.status == HTTP_NOT_FOUND) R.string.chat_result_gone else R.string.chat_result_failed
                if (e.status != HTTP_LOCKED) _state.update { it.copy(notice = Notice(getApplication<Application>().getString(line))) }
                return@launch
            }
            val row = _state.value.chats.firstOrNull { it.id == threadId }
            val shown = OfferFlow.strip(w.messages.map(::toUi), _state.value.answeredOffers)
            sessionsPoll?.cancel()
            _state.update {
                it.copy(
                    threadId = threadId, earlier = mainThreadId != null && threadId != mainThreadId, title = row?.title ?: it.title,
                    messages = shown, hasOlder = w.hasOlder, hasNewer = w.hasNewer, focus = Focus(messageId, ++focusCount),
                    live = null, failed = false, chatsOpen = false, draft = drafts.getString(draftKey(threadId), "").orEmpty(), contexts = emptyList(), files = emptyList(),
                    editing = null, replyingTo = null, offRecord = false, pressed = null, offerResult = null, replyCompletedInSession = false, sessions = SessionsUi(),
                )
            }
            mergeQueued()
            launch { refreshSessions(threadId) }
        }
    }

    /** The newest loaded message was reached in an old place: the next stretch below it is added, and at the end the chat is live again. */
    private fun loadNewer() {
        val s = _state.value
        val tid = s.threadId ?: return
        if (!s.hasNewer || loadingNewer) return
        val last = s.messages.lastOrNull { !it.id.startsWith("local-") } ?: return
        loadingNewer = true
        viewModelScope.launch {
            try {
                val w = client.messageWindow(tid, last.id, before = 0, after = HqClient.MESSAGE_PAGE)
                val newer = w.messages.filter { it.id != last.id }.map(::toUi)
                var reachedLatest = false
                _state.update {
                    if (it.threadId != tid || !it.hasNewer) it
                    else {
                        reachedLatest = !w.hasNewer
                        it.copy(messages = it.messages + newer, hasNewer = w.hasNewer)
                    }
                }
                // Replies that finished while frames were held are read now.
                if (reachedLatest) reconcile()
            } catch (e: HqUnavailable) {
                // The next time the bottom is reached it tries again.
            } finally {
                loadingNewer = false
            }
        }
    }

    /** Back to the newest messages of the open chat. False when HQ did not answer, and nothing changed. */
    private suspend fun toLatest(): Boolean {
        val id = _state.value.threadId ?: return false
        val page = try { client.messages(id) } catch (e: HqUnavailable) {
            _state.update { it.copy(notice = Notice(getApplication<Application>().getString(R.string.chat_result_failed))) }
            return false
        }
        val shown = OfferFlow.strip(page.sortedBy { it.createdAt }.map(::toUi), _state.value.answeredOffers)
        _state.update {
            if (it.threadId != id) it
            else it.copy(messages = shown, hasOlder = page.size >= HqClient.MESSAGE_PAGE, hasNewer = false, focus = null, scrollToBottom = it.scrollToBottom + 1)
        }
        mergeQueued()
        return true
    }

    private fun stop() {
        val id = _state.value.threadId ?: return
        if (services.connection.stop(id)) _state.update { it.copy(notice = Notice("Stopped. What I had so far is kept.")) }
    }

    private fun retry() {
        val q = lastQuestion?.takeIf { it.threadId == _state.value.threadId } ?: return
        val last = _state.value.messages.lastOrNull { it.speaker == Speaker.User && !it.sending } ?: return
        submit(q.text, replaceFrom = last.id, files = q.files, contexts = q.contexts)
    }

    /** There is one long chat, so "a new chat" is the main chat when HQ has one; a blank chat only on an HQ that has none. */
    private fun newChat(keepSheet: Boolean = false) {
        val main = mainThreadId
        if (main != null) {
            if (_state.value.threadId != main) openThread(main)
            return
        }
        sessionsPoll?.cancel()
        _state.update {
            ChatUiState(connected = it.connected, draft = drafts.getString(draftKey(null), "").orEmpty(), chats = it.chats, chatsOpen = keepSheet && it.chatsOpen, suggestions = it.suggestions, now = it.now, laterSupported = it.laterSupported, pillChoices = it.pillChoices, answeredOffers = it.answeredOffers, pillsCleared = it.pillsCleared, offline = it.offline)
        }
        mergeQueued()
    }

    private fun openThread(id: String) {
        val row = _state.value.chats.firstOrNull { it.id == id }
        _state.update {
            it.copy(threadId = id, earlier = mainThreadId != null && id != mainThreadId, title = row?.title ?: it.title, messages = emptyList(), live = null, failed = false, chatsOpen = false,
                draft = drafts.getString(draftKey(id), "").orEmpty(), contexts = emptyList(), files = emptyList(), editing = null, replyingTo = null, offRecord = false, pressed = null, hasOlder = false, hasNewer = false, focus = null, offerResult = null, replyCompletedInSession = false, sessions = SessionsUi())
        }
        sessionsPoll?.cancel()
        mergeQueued()
        viewModelScope.launch { loadMessages(id) }
    }

    /** Opens a chat a link names, but only one that is in the list: an unknown id would blank the open chat and send the next message to nothing. */
    /** The open chat read again (answered offers stay gone, see [OfferFlow.strip]). */
    fun reloadOpen() {
        viewModelScope.launch {
            refreshChats()
            _state.value.threadId?.let { loadMessages(it) }
        }
    }

    /** A Later offer was brought back to [threadId]: open that chat and read it fresh; with no id, read the open one again. */
    fun showBroughtBack(threadId: String?) {
        if (threadId == null) return reloadOpen()
        viewModelScope.launch {
            refreshChats()
            openThread(threadId)
        }
    }

    fun focusComposer() = _state.update { it.copy(focusDraft = it.focusDraft + 1) }

    fun openLinked(id: String) {
        if (_state.value.chats.any { it.id == id }) { openThread(id); return }
        viewModelScope.launch {
            refreshChats()
            if (_state.value.chats.any { it.id == id }) openThread(id) else _state.update { it.copy(notice = Notice(CHAT_GONE)) }
        }
    }

    private suspend fun loadMessages(id: String) {
        viewModelScope.launch { refreshSessions(id) }
        val page = try { client.messages(id) } catch (e: HqUnavailable) {
            // HQ says the chat is gone: its pin goes too. Any other failure keeps everything as it was.
            if (e.status == HTTP_NOT_FOUND) forgetPin(id)
            return
        }
        val shown = OfferFlow.strip(page.sortedBy { it.createdAt }.map(::toUi), _state.value.answeredOffers)
        if (page.any { it.spoken }) SpokenThreads.mark(getApplication(), id)
        shown.mapNotNull { it.clientId }.forEach { cid ->
            pending -= cid
            sentContexts.remove(cid); sentFiles.remove(cid); sentReplace.remove(cid)
        }
        _state.update {
            // An old place opened from a search result is not the newest page; the way back to the latest reads that.
            if (it.threadId != id || it.hasNewer) return@update it
            // Sends the server has not acknowledged yet stay at the end.
            val unsaved = MessageSendState.unsavedLocals(it.messages, shown)
            val full = page.size >= HqClient.MESSAGE_PAGE
            val merged = ChatReducer.mergeLatest(it.messages, shown, full)
            it.copy(messages = merged + unsaved, hasOlder = if (merged.size > shown.size) it.hasOlder else full)
        }
        mergeQueued()
    }

    private fun toUi(m: StoredMessage) = UiMessage.saved(m.id, if (m.role == "user") Speaker.User else Speaker.Reply, m.content, m.tools, m.createdAt, spoken = m.spoken, offer = m.offer, clientId = m.clientId, replyFiles = m.files.map { Attachment(it.name, it.path, it.mime, it.size, it.note, it.fidelity) }, marks = Marks(m.replyTo, m.starredAt != null, m.offRecord), quickReplies = m.quickReplies)

    /**
     * Collapses the offer to its result line at once and tells HQ. Yes acts after HQ has taken the answer (or has no route for it),
     * so a failure puts the offer back instead of sending twice. Not now and Later come back on a failure too.
     */
    private fun answerOffer(id: String, answer: OfferAnswer) {
        if (!OfferFlow.canAnswer(_state.value, id)) return
        val offer = _state.value.messages.first { it.id == id }.offer ?: return
        _state.update { OfferFlow.answered(it, id, answer) }
        if (answer != OfferAnswer.Yes) startResultTimer()
        viewModelScope.launch {
            var status: Int? = null
            try {
                client.postJson("/api/offers/answer", org.json.JSONObject().put("message_id", id).put("answer", answer.wire))
            } catch (e: Exception) {
                android.util.Log.w("ChatViewModel", "could not record the answer to an offer", e)
                status = (e as? HqUnavailable)?.status ?: 0
                _state.update { OfferFlow.failed(it, id, offer, answer, status, flowTexts()) }
            }
            if (answer == OfferAnswer.Yes && OfferFlow.yesProceeds(status)) {
                val s = _state.value
                if (offer.send && s.connected && !s.running) submit(offer.reply, replaceFrom = null, files = emptyList(), contexts = emptyList()) else setDraft(offer.reply)
            }
        }
    }

    private fun flowTexts() = getApplication<Application>().let { FlowTexts(it.getString(R.string.chat_send_retry), it.getString(R.string.chat_offer_gone)) }

    /** The result line goes by itself, so the slot is free for the next thing. */
    private fun startResultTimer() {
        resultTimer?.cancel()
        resultTimer = viewModelScope.launch { delay(RESULT_MS); _state.update { it.copy(offerResult = null) } }
    }

    /** Fewer like this and Never show this on a pill. The pill leaves at once; HQ's answer decides whether to announce it or put it back. */
    private fun tellHq(capability: String, route: String, done: Int) {
        if (capability.isBlank()) return
        val before = _state.value
        _state.update { PillFlow.removed(it, capability) }
        viewModelScope.launch {
            try {
                client.postJson("/api/offers/$route", org.json.JSONObject().put("type", capability))
                _state.update { PillFlow.confirmed(it, getApplication<Application>().getString(done)) }
            } catch (e: Exception) {
                android.util.Log.w("ChatViewModel", "could not tell HQ about a pill", e)
                _state.update { PillFlow.failed(it, before, (e as? HqUnavailable)?.status ?: 0, flowTexts()) }
            }
        }
    }

    /** Pins or unpins a chat; the six pins are kept in this phone's preferences and nowhere else. */
    private fun pinChat(id: String) {
        val app = getApplication<Application>()
        when (val change = Pins.toggle(Pins.parse(pins.getString(PIN_KEY, null)), id)) {
            Pins.Change.Full -> _state.update { it.copy(notice = Notice(app.getString(R.string.chat_pin_full, Pins.MAX))) }
            is Pins.Change.Done -> {
                pins.edit().putString(PIN_KEY, Pins.encode(change.ids)).apply()
                _state.update { it.copy(chats = Pins.apply(it.chats, change.ids), notice = Notice(app.getString(if (change.pinned) R.string.chat_pinned_done else R.string.chat_unpinned_done))) }
            }
        }
    }

    private fun forgetPin(id: String) {
        val now = Pins.parse(pins.getString(PIN_KEY, null))
        if (id !in now) return
        val left = Pins.forget(now, id)
        pins.edit().putString(PIN_KEY, Pins.encode(left)).apply()
        _state.update { it.copy(chats = Pins.apply(it.chats, left)) }
    }

    /** The archive window closed without Undo (the notice went, or another archive began): the chat is gone for good, and so is its pin. */
    private fun commitArchive() {
        archiving?.first?.let(::forgetPin)
        archiving = null
    }

    /** Hides the line at once; the person is told whether it was scheduled. */
    private fun scheduleOffer(id: String, at: Long) {
        _state.update { s -> s.copy(messages = s.messages.map { if (it.id == id) it.copy(offer = null) else it }) }
        viewModelScope.launch {
            val saved = try {
                client.postJson("/api/offers/answer", org.json.JSONObject().put("message_id", id).put("answer", "scheduled").put("at", at))
                true
            } catch (e: Exception) {
                android.util.Log.w("ChatViewModel", "could not schedule an offer", e)
                false
            }
            _state.update { it.copy(notice = Notice(if (saved) OFFER_SCHEDULED else OFFER_NOT_SCHEDULED)) }
        }
    }


    /** Fetches the note first and opens the sheet when it is in hand, so a chip can say "Opening…" and a missing note never flashes an empty sheet. */
    private fun openNote(path: String) {
        val s = _state.value
        if (path in s.missingNotes) { _state.update { it.copy(notice = Notice(NOTE_GONE)) }; return }
        if (s.openingNote != null) return
        _state.update { it.copy(openingNote = path) }
        viewModelScope.launch {
            try {
                val body = client.note(path)
                val pinned = try { body.path in client.pinned() } catch (e: HqUnavailable) { false }
                _state.update { st ->
                    val writer = st.messages.lastOrNull { m -> StepCards.of(m.tools).written.any { it.path == body.path } }
                    val age = writer?.let { if (it.createdAt.isBlank()) "just now" else ChatTime.since(it.createdAt) }
                    val sheet = NoteSheet(body.path, NoteRefs.title(body.path), NoteRefs.folderTrail(body.path), body.content, body.truncated, age, pinned)
                    st.copy(openingNote = null, note = sheet)
                }
            } catch (e: NoteNotFound) {
                _state.update { it.copy(openingNote = null, missingNotes = it.missingNotes + path, notice = Notice(NOTE_GONE)) }
            } catch (e: HqUnavailable) {
                _state.update { it.copy(openingNote = null, notice = Notice("Couldn\'t open the note. HQ didn\'t answer in time. Try again.")) }
            }
        }
    }

    private fun togglePin() {
        val sheet = _state.value.note ?: return
        val pin = !sheet.pinned
        _state.update { it.copy(noteMenu = false) }
        viewModelScope.launch {
            try {
                client.setPinned(sheet.path, pin)
                _state.update { s -> s.copy(note = s.note?.takeIf { it.path == sheet.path }?.copy(pinned = pin) ?: s.note, notice = Notice(if (pin) "Pinned to the top of the Vault" else "Unpinned")) }
            } catch (e: HqUnavailable) {
                _state.update { it.copy(notice = Notice("Couldn\'t change the pin. HQ didn\'t answer in time. Try again.")) }
            }
        }
    }

    /** The note joins the next message as a chip; HQ reads only what is attached. */
    private fun askAbout(path: String) {
        val item = ContextRef(ContextRef.Kind.Note, path, NoteRefs.title(path))
        _state.update { it.copy(contexts = if (item in it.contexts) it.contexts else it.contexts + item, note = null) }
    }

    /** Fetches the file to the app's cache and hands it to whichever app opens that kind of file. */
    private fun openFile(file: Attachment) {
        viewModelScope.launch {
            try {
                val dest = File(getApplication<Application>().cacheDir, "chat-files/${file.name.replace('/', '_')}")
                client.download(file.path, dest)
                val app = getApplication<Application>()
                val uri = FileProvider.getUriForFile(app, "${app.packageName}.files", dest)
                val view = Intent(Intent.ACTION_VIEW).setDataAndType(uri, file.mime.ifBlank { "*/*" })
                    .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
                app.startActivity(view)
            } catch (e: HqUnavailable) {
                _state.update { it.copy(notice = Notice("Couldn\'t fetch the file. HQ didn\'t answer in time. Try again.")) }
            } catch (e: ActivityNotFoundException) {
                _state.update { it.copy(notice = Notice("No app on this phone can open that file.")) }
            }
        }
    }

    /** Makes the file in this format on HQ, fetches it, and hands it to the share sheet (which also saves to Files or Drive). */
    private fun exportFile(file: Attachment, format: String) {
        val note = file.note ?: return
        viewModelScope.launch {
            val app = getApplication<Application>()
            try {
                _state.update { it.copy(notice = Notice(app.getString(R.string.chat_file_exporting))) }
                val made = client.postJson("/api/suite/export", JSONObject().put("path", note).put("format", format))
                val entry = made.getJSONArray("files").getJSONObject(0)
                val name = entry.getString("name")
                val dest = File(app.cacheDir, "chat-files/${name.replace('/', '_')}")
                client.download(entry.getString("path"), dest)
                val uri = FileProvider.getUriForFile(app, "${app.packageName}.files", dest)
                val send = Intent(Intent.ACTION_SEND).setType(entry.optString("mime", "").ifBlank { "*/*" })
                    .putExtra(Intent.EXTRA_STREAM, uri).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                app.startActivity(Intent.createChooser(send, name).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                _state.update { it.copy(notice = Notice(made.optString("fidelity", ""))) }
            } catch (e: HqUnavailable) {
                _state.update { it.copy(notice = Notice(app.getString(R.string.chat_file_export_failed))) }
            } catch (e: JSONException) {
                _state.update { it.copy(notice = Notice(app.getString(R.string.chat_file_export_failed))) }
            }
        }
    }

    private fun openTable(table: Block.Table) {
        val title = _state.value.title
        val caption = "$title · ${table.rows.size} rows · ${table.headers.size} columns"
        _state.update { it.copy(page = Page.Table(table, caption)) }
    }

    /**
     * A question typed on a note's page: sent to the thread in use with that note attached, leaving the composer's own draft alone.
     * The message names the note on its first line, so the note's page finds it and its answer in the thread later on.
     */
    private fun askAboutNote(path: String, title: String, question: String) {
        submit(NoteAsks.askText(path, question), replaceFrom = null, files = emptyList(), contexts = listOf(ContextRef(ContextRef.Kind.Note, path, title)))
    }

    /** Puts these notes in the main chat's box as attachments, as "Ask HQ about these notes" does from search. */
    fun startChatWith(items: List<ContextRef>) {
        newChat()
        _state.update { it.copy(contexts = items.take(MAX_ATTACHED)) }
    }

    private var sessionsPoll: Job? = null

    private suspend fun refreshSessions(threadId: String) {
        val fresh = try { client.watchedSessions(threadId) } catch (e: HqUnavailable) {
            // Keep what is shown; only a person looking at the sheet needs to hear it failed.
            if (_state.value.sessions.open && threadId == _state.value.threadId) notifySessions(R.string.sessions_load_failed)
            return
        }
        _state.update { if (it.threadId != threadId) it else it.copy(sessions = SessionsReducer.loaded(it.sessions, fresh)) }
    }

    private fun refreshSessionsOnce() {
        val id = _state.value.threadId ?: return
        viewModelScope.launch { refreshSessions(id) }
    }

    private fun notifySessions(text: Int) = _state.update { it.copy(notice = Notice(getApplication<Application>().getString(text))) }

    /** While the sheet is open the list is read again every few seconds, so a status change shows without a sync event. */
    private fun openSessions() {
        val id = _state.value.threadId ?: return
        _state.update { it.copy(sessions = it.sessions.copy(open = true)) }
        sessionsPoll?.cancel()
        sessionsPoll = viewModelScope.launch {
            while (true) {
                refreshSessions(id)
                delay(SESSIONS_POLL_MS)
            }
        }
    }

    private fun closeSessions() {
        sessionsPoll?.cancel()
        _state.update { it.copy(sessions = it.sessions.copy(open = false)) }
    }

    private fun setSessionDrive(id: String, drive: Boolean) {
        val before = _state.value.sessions
        val was = before.sessions.firstOrNull { it.id == id }?.drive ?: return
        if (id in before.busy) return
        _state.update { it.copy(sessions = SessionsReducer.driveRequested(it.sessions, id, drive)) }
        viewModelScope.launch {
            try {
                val saved = client.setSessionDrive(id, drive)
                _state.update { it.copy(sessions = SessionsReducer.driveSaved(it.sessions, saved)) }
            } catch (e: HqUnavailable) {
                _state.update { it.copy(sessions = SessionsReducer.driveFailed(it.sessions, id, was)) }
                notifySessions(if (e.status == HTTP_CONFLICT) R.string.sessions_drive_refused else R.string.sessions_drive_failed)
            }
        }
    }

    private fun stopWatching(id: String) {
        if (id in _state.value.sessions.busy) return
        _state.update { it.copy(sessions = SessionsReducer.stopRequested(it.sessions, id)) }
        viewModelScope.launch {
            try {
                client.unwatchSession(id)
                _state.update { it.copy(sessions = SessionsReducer.stopped(it.sessions, id)) }
            } catch (e: HqUnavailable) {
                _state.update { it.copy(sessions = SessionsReducer.stopFailed(it.sessions, id)) }
                notifySessions(R.string.sessions_unwatch_failed)
            }
        }
    }

    private fun backToMain() {
        mainThreadId?.let(::openThread)
    }

    private fun openChats() {
        _state.update { it.copy(chatsOpen = true, chatSearch = "") }
        viewModelScope.launch { refreshChats() }
    }

    private var openedLatest = false

    private suspend fun openLatest() {
        refreshSuggestions()
        refreshNow()
        refreshChats()
        val s = _state.value
        val untouched = s.threadId == null && s.messages.isEmpty() && s.draft.isBlank() && !s.chatsOpen
        // The main chat when HQ has one, else the newest chat as before.
        val first = mainThreadId ?: s.chats.firstOrNull()?.id
        if (!openedLatest && untouched) first?.let { openedLatest = true; openThread(it) }
    }

    /** What the empty chat offers: HQ's own pick of what works here. Keeps the last answer when hq is not reachable. */
    private suspend fun refreshSuggestions() {
        val picked = try { client.capabilitySuggestions() } catch (e: HqUnavailable) { return }
        _state.update { it.copy(suggestions = picked, pillsCleared = false) }
    }

    /** The main chat's id, once the list said which it is. Opened by default; never archived. */
    private var mainThreadId: String? = null

    private suspend fun refreshChats() {
        val list = try { client.threads() } catch (e: HqUnavailable) { return }
        mainThreadId = list.mainThreadId
        val spokenIds = SpokenThreads.all(getApplication())
        val rows = list.threads.map { t ->
            val group = ChatTime.group(t.updatedAt)
            val snippet = ChatPreview.snippet(t.preview) { n -> getApplication<Application>().resources.getQuantityString(R.plurals.chat_files, n, n) }
            val spoken = t.id in spokenIds
            val body = if (group == Group.Today && snippet.isNotEmpty()) "${ChatTime.age(t.updatedAt)} · $snippet" else snippet
            val subtitle = if (spoken) listOf(getApplication<Application>().getString(R.string.chat_spoken), body).filter { it.isNotEmpty() }.joinToString(" · ") else body
            ChatRow(t.id, t.title.ifBlank { ChatUiState.NEW_CHAT }, subtitle, group, t.id in list.running, t.unread > 0, spoken, hasDraft = drafts.getString(draftKey(t.id), "").orEmpty().isNotBlank(), isPrivate = t.isPrivate)
        }
        val shown = Pins.apply(rows.filter { it.id != archiving?.first }, Pins.parse(pins.getString(PIN_KEY, null)))
        _state.update { s -> s.copy(chats = shown, earlier = s.threadId != null && mainThreadId != null && s.threadId != mainThreadId) }
    }

    /** The server is told at once; Undo inside the window asks it to bring the chat back. */
    private fun archive(id: String) {
        // HQ refuses to archive the main chat; do not hide it for the length of the undo.
        if (id == mainThreadId) return
        archiving?.second?.cancel()
        commitArchive()
        val app = getApplication<Application>()
        _state.update { it.copy(chats = it.chats.filter { row -> row.id != id }, notice = Notice(app.getString(R.string.undo_chat_archived), app.getString(R.string.undo), timeoutMs = ARCHIVE_UNDO_MS)) }
        archiving = id to viewModelScope.launch {
            try { client.archive(id) } catch (e: HqUnavailable) {
                _state.update { it.copy(notice = null) }
                refreshChats()
                return@launch
            }
            if (_state.value.threadId == id) newChat(keepSheet = true)
        }
    }

    private fun undoArchive() {
        val (id, timer) = archiving ?: return
        timer.cancel()
        archiving = null
        val app = getApplication<Application>()
        viewModelScope.launch {
            val result = Undo.restore(ClientRestore(client), UndoKind.Thread, id)
            _state.update { it.copy(notice = Undo.failLine(app, result)?.let(::Notice)) }
            refreshChats()
        }
    }

    private fun showReplyNotice(event: ChatEvent.ReplyNotice) {
        // HQ already checked; this only covers the moment between its decision and the owner opening the chat.
        if (!shouldShowReplyNotice(AppVisibility.visible, AppVisibility.inChat)) return
        val app = getApplication<Application>()
        if (!hasNotificationPermission(app)) return
        val link = event.threadId ?: _state.value.threadId
        val words = NoticeWords.replied(app, event.count, event.needs)
        val channel = if (event.needs) AlertPoster.NEEDS else AlertPoster.UPDATES
        // A burst or a question says only that: the preview of one reply would be a guess about which one mattered.
        if (event.needs || event.count > 1 || link == null || !AlertPoster.detailsNow(app)) {
            postReplyNotice(app, link, channel, words.title, words.body)
            return
        }
        viewModelScope.launch {
            postReplyNotice(app, link, channel, words.title, replyPreview(link) ?: words.body)
        }
    }

    private suspend fun replyPreview(threadId: String): String? {
        val local = if (threadId == _state.value.threadId) _state.value.messages.lastOrNull { it.speaker == Speaker.Reply }?.text else null
        val raw = local ?: try {
            client.messages(threadId, limit = REPLY_PREVIEW_MESSAGES).lastOrNull { it.role != "user" }?.content
        } catch (e: HqUnavailable) {
            null
        }
        return raw?.trim()?.take(REPLY_PREVIEW_CHARS)?.ifBlank { null }
    }

    private fun postReplyNotice(c: Context, threadId: String?, channel: String, title: String, body: String) {
        val tap = AlertPoster.open(c, if (threadId == null) "hq://chat" else "hq://chat/$threadId", counted = true)
        val notice = AlertPoster.simpleNotice(c, channel, title, body, tap)
        // One id for every reply notice: the newest takes the place of the last, so the shade never fills up.
        c.getSystemService(NotificationManager::class.java)?.notify(AlertPoster.notificationId(REPLY_NOTICE_PREFIX), notice)
    }

    private fun hasNotificationPermission(c: Context): Boolean =
        Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
            c.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED

    fun checkAssistantOffer() {
        val app = getApplication<Application>()
        val show = LaterAskDecider.shouldOfferAssistantOnResume(
            hasLocalOffer = _state.value.localOffer != null,
            voiceTurnDone = LaterAsksPrefs.voiceTurnDone(app),
            available = example.hq.spike.voice.AssistantRole.available(app),
            held = example.hq.spike.voice.AssistantRole.held(app),
            askedBefore = LaterAsksPrefs.wasAsked(app, LocalOfferKind.Assistant),
        )
        if (show) _state.update { it.copy(localOffer = LaterAsksPrefs.buildOffer(app, LocalOfferKind.Assistant)) }
    }

    private fun maybeOfferCalendar() {
        val app = getApplication<Application>()
        val show = CalendarAsk.shouldShow(
            isCalendarRequest = true,
            hasPermission = example.hq.spike.calendar.AndroidCalendarStore.hasPermission(app),
            askedBefore = LaterAsksPrefs.wasAsked(app, LocalOfferKind.Calendar),
        )
        if (show) _state.update { it.copy(localOffer = LaterAsksPrefs.buildOffer(app, LocalOfferKind.Calendar)) }
    }

    private fun maybeOfferMessaging(threadMatches: Boolean, stopped: Boolean) {
        val app = getApplication<Application>()
        val storedKeys = example.hq.spike.KeyVault.names(app)
        val hasRelay = TELEGRAM in storedKeys || DISCORD in storedKeys
        val show = LaterAskDecider.shouldOfferMessagingOnTurnEnd(
            state = _state.value,
            hasRelayToken = hasRelay,
            askedBefore = LaterAsksPrefs.wasAsked(app, LocalOfferKind.Messaging),
            threadMatches = threadMatches,
            stopped = stopped,
        )
        if (show) _state.update { it.copy(localOffer = LaterAsksPrefs.buildOffer(app, LocalOfferKind.Messaging)) }
    }

    private fun maybeOfferRepo(text: String) {
        val app = getApplication<Application>()
        val show = LaterAskDecider.shouldOfferRepoOnSubmit(
            fromComposer = true,
            sendSucceeded = true,
            text = text,
            githubConnected = isGithubConnected(),
            askedBefore = LaterAsksPrefs.wasAsked(app, LocalOfferKind.Repo),
            hasLocalOffer = _state.value.localOffer != null,
        )
        if (show) _state.update { it.copy(localOffer = LaterAsksPrefs.buildOffer(app, LocalOfferKind.Repo)) }
    }

    private fun answerLocalOffer(kind: LocalOfferKind, accepted: Boolean) {
        LaterAsksPrefs.markAsked(getApplication(), kind)
        val showNotNow = !accepted && kind != LocalOfferKind.Calendar
        _state.update {
            it.copy(
                localOffer = null,
                offerResult = if (showNotNow) OfferResult.NotNow else it.offerResult,
            )
        }
        if (showNotNow) startResultTimer()
        if (accepted) onLocalOfferAccepted(kind)
    }

    private fun draftKey(threadId: String?) = threadId ?: NEW_CHAT_KEY

    private companion object {
        const val TELEGRAM = "HQ_RELAY__TELEGRAM_TOKEN"
        const val DISCORD = "HQ_RELAY__DISCORD_TOKEN"
        const val DRAFT_PREFS = "chat_drafts"
        const val PIN_PREFS = "chat_pins"
        const val PIN_KEY = "ids"
        const val RESULT_MS = 6_000L
        const val ARCHIVE_UNDO_MS = 8_000L
        const val HTTP_NOT_FOUND = 404
        const val HTTP_LOCKED = 423
        /** Neighbours shown on each side of a search result. */
        const val WINDOW_SPAN = 20
        const val HTTP_CONFLICT = 409
        const val SESSIONS_POLL_MS = 5_000L
        const val NEW_CHAT_KEY = "new"
        const val MAX_ATTACHED = 10
        const val REPLY_PREVIEW_CHARS = 160
        const val REPLY_PREVIEW_MESSAGES = 10
        const val REPLY_NOTICE_PREFIX = "reply:"
        const val NOTE_GONE = "That note is not in your Vault any more"
        const val OFFER_SCHEDULED = "I will bring this back then."
        const val OFFER_NOT_SCHEDULED = "Could not schedule that. Try again."
        const val CHAT_GONE = "That chat is not in your list"
    }
}

/** HQ's reply notice is shown unless the owner opened the chat since HQ decided to send it. */
internal fun shouldShowReplyNotice(appVisible: Boolean, inChatPlace: Boolean): Boolean = !(appVisible && inChatPlace)

/** [text] added after what is already typed, or alone when the field is empty; typing is never replaced. */
internal fun draftWith(now: String, text: String): String = if (now.isBlank()) text else now.trimEnd() + "\n\n" + text
