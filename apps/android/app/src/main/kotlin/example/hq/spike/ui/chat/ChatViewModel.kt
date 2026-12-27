package example.hq.spike.ui.chat

import android.app.Application
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import example.hq.spike.data.StreamMark
import example.hq.spike.data.TopicItem
import example.hq.spike.data.ChatEvent
import example.hq.spike.data.ChatOutbox
import example.hq.spike.data.HqClient
import example.hq.spike.data.messageWindow
import example.hq.spike.R
import org.json.JSONObject
import example.hq.spike.data.HqServices
import example.hq.spike.data.Connection
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.QuickKind
import example.hq.spike.data.SendMarks
import example.hq.spike.data.TopicRef
import example.hq.spike.data.bringTopicBack
import example.hq.spike.data.editImpact
import example.hq.spike.data.topicChats
import example.hq.spike.data.topicDetail
import example.hq.spike.data.StoredMessage
import example.hq.spike.data.SavedChat
import example.hq.spike.data.SavedCopy
import org.json.JSONArray
import example.hq.spike.ui.chat.blocks.Attachment
import java.util.UUID
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import online.agenthq.lexicon.WordFix
import example.hq.spike.data.createNote
import example.hq.spike.data.note
import java.time.Instant

class ChatViewModel(app: Application) : AndroidViewModel(app) {
    private val services = HqServices.get(app)
    private val client = services.client
    private val drafts = DraftKeeper(PrefsDraftStore(app.getSharedPreferences(DRAFT_PREFS, Context.MODE_PRIVATE)), viewModelScope)
    private val starToasts = StarToastCount(app.getSharedPreferences(StarToastCount.PREFS, Context.MODE_PRIVATE))
    private var resultTimer: Job? = null
    private val briefFold = BriefFoldStore(app.getSharedPreferences(BriefFoldStore.PREFS, Context.MODE_PRIVATE))
    private val _state = MutableStateFlow(ChatUiState(briefFolded = briefFold.read()))
    val state: StateFlow<ChatUiState> = _state

    /** Client ids of the questions this phone sent, so their saved copies can replace the local ones. */
    private val pending = mutableSetOf<String>()

    /** What was attached to each question in flight, so a send that fails puts the chips back. */
    private val sentContexts = mutableMapOf<String, List<ContextRef>>()
    private val sentFiles = mutableMapOf<String, List<PendingFile>>()
    private val composer = ComposerController(app, client, _state, viewModelScope)
    private val words = example.hq.spike.voice.PersonalWords.get(app)
    private val dictation = ComposerDictation(app, _state, viewModelScope, keep = { text -> setDraft(text) }, heard = ::offerFixes)
    private val exporter = NoteExporter(app, client, viewModelScope)
    private val sessions = SessionsController(app, client, _state, viewModelScope)
    private val noteFiles = NoteFileController(app, client, _state, viewModelScope)
    private val topics = TopicsController(client, _state, viewModelScope, { mainThreadId }, ::toUi) { OfferFlow.strip(it, _state.value.answeredOffers) }
    private val topicActions = TopicActions(app, client, _state, viewModelScope) { topics.refresh() }
    private val topicChats = TopicChats(client, _state, viewModelScope)
    /** A message from a topic's page is waiting for that topic's chat to be made, so a second tap does not send it twice. */
    private var movingToChat = false
    /** A message was tapped to send and HQ is being asked something first (the newest messages, or what an edit removes). */
    private var gettingReady = false
    private val declines = FoldDeclineStore(app.getSharedPreferences(FoldDeclineStore.PREFS, Context.MODE_PRIVATE))
    private val edits = TopicEdits(app, client, _state, viewModelScope, topicActions, topics, declines)
    private val awayPrefs = app.getSharedPreferences(AWAY_PREFS, Context.MODE_PRIVATE)
    private val replyNotices = ReplyNotifier(app, client, _state, viewModelScope)
    private val localOffers = LocalOffers(
        app, _state,
        githubConnected = { isGithubConnected() },
        startResultTimer = { startResultTimer() },
        onAccepted = { kind -> onLocalOfferAccepted(kind) },
    )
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
    private var frozen = false
    /** The main chat's id, once the list said which it is. Opened by default. Declared above [init], which reads the saved chat into it. */
    private var mainThreadId: String? = null

    /** The chats just left, drawn again at once on the way back. */
    private val kept = ChatKept()

    /** The topic whose chat was open when the owner moved to the main chat. */
    private var leftTopic: TopicRef? = null
    private var openedLatest = false
    private val savedChat = SavedChat(SavedCopy.of(app))
    var onLocalOfferAccepted: (LocalOfferKind) -> Unit = {}
    /** Set by the shell: where the Shelf opens. */
    var onOpenShelf: () -> Unit = {}
    var isGithubConnected: () -> Boolean = { false }

    val actions = ChatActions(
        onDraft = ::setDraft, onDictate = dictation::start, onStopDictating = dictation::stop, onDictateSend = ::stopAndSend, onAcceptFix = ::acceptFix, onRejectFix = ::rejectFix, onPicking = dictation::expectAway, onWantSpeech = { example.hq.spike.voice.VoiceEngines.speechReady(getApplication<Application>()).want() }, onSend = ::send, onRetrySend = ::retrySend, onRemoveQueued = ::removeQueued, onQuickReply = ::quickReply, onQuickOther = ::replyTo, onNowPick = ::pickNow, onNowAnswer = ::answerNow,
        brief = BriefActions(onToggle = ::toggleBrief, onFold = ::foldBrief, onGotIt = { actOnBrief("ack", BriefReceipt.Acked) }, onSnooze = { actOnBrief("snooze", BriefReceipt.Snoozed) }, onSkip = { actOnBrief("skip", BriefReceipt.Skipped) }, onStart = ::startFromBrief, onChoose = ::chooseOnBrief, onUndo = ::undoBrief, onRowAct = ::rowActOnBrief),
        onStop = ::stop, onSendNow = ::sendNow, onRetry = ::retry,
        onBeside = { beside -> _state.update { it.copy(besideChosen = beside) } }, onAsksOwner = { asks -> _state.update { it.copy(asksOwner = asks) } },
        onOpenJob = { openThread(it.threadId, job = it) }, onStopJob = ::stopThread,
        onBackToMain = { leftTopic = null; backToMain() }, onOpenChat = { openThread(it) },
        onUndo = ::noticeAction, onDismissNotice = { _state.update { it.copy(notice = null) } },
        onNotice = { text -> _state.update { it.copy(notice = Notice(text)) } },
        onOpenNote = noteFiles::open, onCloseNote = { _state.update { it.copy(note = null) } }, onAskAboutNote = noteFiles::askAbout,
        onOpenChart = { spec -> _state.update { it.copy(page = Page.Chart(spec)) } }, onOpenTable = noteFiles::openTable,
        onClosePage = { _state.update { it.copy(page = null) } }, onOpenFile = noteFiles::openFile, onExportFile = noteFiles::exportFile,
        onShowPicture = noteFiles::show, onOpenFileOutside = noteFiles::openOutside,
        onRemoveContext = composer::removeContext,
        onOpenAdd = composer::openAdd, onCloseAdd = composer::closeAdd, onPickKind = composer::openPicker, onPickerQuery = composer::queryPicker,
        onClosePicker = composer::closePicker, onChoose = composer::choose, onFiles = composer::addFiles, onRetryFile = composer::retry,
        onRemoveFile = composer::removeFile, onLongPress = { id -> _state.update { it.copy(pressed = id) } },
        onCloseSheet = { _state.update { it.copy(pressed = null) } }, onSelectText = { text -> _state.update { it.copy(pressed = null, page = Page.SelectText(text, formatted = it.pressed?.let(it::findMessage)?.speaker == Speaker.Reply)) } },
        onRegenerate = ::regenerate, onEditResend = ::editResend, onCancelEdit = { _state.update(::leaveEdit) },
        onNoteMenu = { open -> _state.update { it.copy(noteMenu = open) } }, onTogglePin = noteFiles::togglePin,
        onExport = { _state.value.note?.let { n -> _state.update { it.copy(noteMenu = false) }; exporter.choose(n.path, n.title, n.body) } }, onExportFormat = exporter::start, onExportClose = exporter::close, onExportAgain = exporter::again,
        onLoadOlder = ::loadOlder, onLoadNewer = ::loadNewer, onToLatest = { viewModelScope.launch { toLatest() } }, onOffer = ::answerOffer, onScheduleOffer = ::scheduleOffer, onFewer = { id -> tellHq(id, "fewer", R.string.chat_pill_fewer_done) }, onNever = { id -> tellHq(id, "never", R.string.chat_pill_never_done) },
        onOpenSessions = sessions::open, onCloseSessions = sessions::close, onRefreshSessions = sessions::refreshOnce, onStopWatching = sessions::stopWatching, onOpenTeam = sessions::openTeam, onCloseTeam = sessions::closeTeam, onStopTeam = sessions::stopTeam,
        onLocalOfferAnswer = localOffers::answer,
        onReply = ::replyTo, onCancelReply = { _state.update { it.copy(replyingTo = null) } },
        onToggleOffRecord = { _state.update { it.copy(offRecord = !it.offRecord) } }, onStar = ::star,
        onSaveToVault = ::saveToVault, onMakeTask = ::makeTask, onUsed = { id -> _state.update { it.copy(pressed = null, used = id) } },
        onCloseUsed = { _state.update { it.copy(used = null) } }, onOpenShelf = { _state.update { it.copy(notice = null) }; onOpenShelf() }, onOpenLink = ::openLink,
        onAskNote = ::askAboutNote,
        onOpenTopic = topics::openTopic, onTopicChat = { ref -> showTopic(ref) }, onSay = ::sendPrompt, onFocusComposer = ::focusComposer, onFocusServed = ::focusServed, onCloseTopic = topics::closeTopic, onRetryTopic = topics::retryPage,
        onTopicOlder = topics::pageOlder, onTopicNewer = topics::pageNewer, onOpenGroup = topics::openGroup, onCloseGroup = topics::closeGroup,
        onTopicsRefresh = topicChats::refresh, onTopicsSearch = topicChats::search,
        onUndoFolds = topicActions::undoFolds,
        topicEdits = TopicEditActions(
            onStartFold = edits::startFold, onToggle = edits::toggle, onCancelPick = edits::cancelPick, onName = edits::setName, onClearInto = edits::clearInto,
            onFold = edits::fold, onMoveLoose = { edits.move(example.hq.spike.data.TopicTarget.Loose) },
            onChoose = { purpose ->
                val t = _state.value.topics
                edits.choose(purpose, when (purpose) { ChoosePurpose.MoveTo -> t.pick?.from?.id; ChoosePurpose.MergeInto -> t.fix?.ref?.id; ChoosePurpose.FoldInto -> null })
            },
            onCloseChoice = edits::closeChoice, onQuery = edits::setQuery, onChoice = edits::choice,
            onOpenFix = edits::openFix, onCloseFix = edits::closeFix, onFixStep = edits::fixStep, onFixName = edits::fixName,
            onRename = edits::rename, onKeepOpen = edits::keepOpen, onRemove = edits::remove, onMoveOut = edits::startMove,
            onFoldOffer = edits::foldOffer, onDeclineOffer = edits::declineOffer, onDropGo = ::dropGo, onDropKeep = ::dropKeep,
        ),
    )

    init {
        showSavedChat()
        // Subjects already refused on this phone are not offered again.
        _state.update { it.copy(topics = it.topics.copy(offerGone = declines.all())) }
        // Topic names are words the owner uses: dictation offers them when it may have misheard one.
        viewModelScope.launch { _state.map { it.topics.items }.distinctUntilChanged().collect { items -> words.given("topics", topicNames(items)) } }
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

    /** Streamed words wait here for [TextBatch.HOLD_MS] and go on together; every other event first takes what is waiting, so nothing is reordered. */
    private val textBatch = TextBatch()
    private var textFlush: Job? = null

    private fun handle(event: ChatEvent) {
        if (event is ChatEvent.Text) {
            if (!textBatch.accepts(event)) flushText()
            textBatch.add(event)
            if (textFlush == null) textFlush = viewModelScope.launch { delay(TextBatch.HOLD_MS); textFlush = null; flushText() }
            return
        }
        flushText()
        handleNow(event)
    }

    private fun flushText() {
        textBatch.take()?.let { handleNow(it) }
    }

    private fun handleNow(event: ChatEvent) {
        // Opened part way back from a search result: live frames would land in the middle of old messages, so they wait for the latest.
        if (!heldWhileAway(event)) _state.update { ChatReducer.apply(it, event, pending) }
        if (CalendarAsk.isCalendarEvent(event)) localOffers.maybeCalendar()
        when (event) {
            // A message that waited on the phone stays in the outbox, which keeps HQ's reason or sends it after the reply.
            is ChatEvent.Rejected -> if (event.clientId in pending && outbox.all().none { it.clientId == event.clientId }) rejectSend(event.clientId!!, event.reason)
            // HQ has a message sent mid-reply: it left the outbox, so the waiting copy is drawn as HQ's now. Its id stays pending
            // until HQ's saved copy arrives, either as SteerApplied or, when the reply ended first, as the start of its own reply.
            is ChatEvent.SteerAccepted -> event.clientId?.let { cid -> outbox.remove(cid); mergeQueued() }
            is ChatEvent.SteerApplied -> event.clientId?.let { cid -> pending -= cid; sentContexts.remove(cid); sentFiles.remove(cid); sentMarks.remove(cid) }
            is ChatEvent.StreamUpdate -> event.clientId?.let { cid -> pending -= cid; sentContexts.remove(cid); sentFiles.remove(cid); sentMarks.remove(cid) }
            is ChatEvent.TurnStart -> {
                topicChats.refresh()
                event.clientId?.let { cid ->
                    pending -= cid
                    sentContexts.remove(cid); sentFiles.remove(cid); sentReplace.remove(cid); sentMarks.remove(cid)
                }
                // A first message was sent before its chat had an id; Retry finds it by that id.
                lastQuestion = lastQuestion?.let { q -> if (q.threadId == null && event.threadId != null && event.clientId != null) LastQuestion(event.threadId, q.text, q.files, q.contexts) else q }
            }
            is ChatEvent.TurnEnd -> {
                topicChats.refresh()
                // A reply just landed: what HQ says is pending waits for a quiet gap instead of sitting under every answer.
                _state.update { it.copy(nowShowAt = NowSuggestions.showAtAfterReply(System.currentTimeMillis())) }
                if (event.threadId == _state.value.threadId) viewModelScope.launch {
                    // The live copy has tool arguments cut at 4000 characters and no ids; the saved one is whole.
                    // The topic page is read first: the question and the reply are saved by now, and the page keeps them on screen until the chat is read.
                    topics.refreshPage()
                    event.threadId?.let { loadMessages(it, recent = true) }
                    refreshChats()
                    refreshNow()
                    refreshBrief()
                    localOffers.maybeMessaging(threadMatches = true, stopped = event.stopped)
                }
            }
            // HQ decided this reply is worth an alert: it heard that no device shows the chat, folded a burst, and ignored helper turns.
            is ChatEvent.ReplyNotice -> replyNotices.show(event)
            // A turn_end may be among the frames that were lost, so the running state is checked as after a reconnect.
            is ChatEvent.Lagged -> viewModelScope.launch { reconcile() }
            // HQ already had a message that waited here: its saved copy is read in its place.
            is ChatEvent.Duplicate -> event.threadId?.takeIf { it == _state.value.threadId }?.let { id -> viewModelScope.launch { loadMessages(id) } }
            // Answered on another device, or a new one was made.
            is ChatEvent.BriefsChanged -> viewModelScope.launch { refreshBrief() }
            is ChatEvent.ScreenChanged -> services.screenChanged()
            is ChatEvent.TopicsSync -> {
                topics.onSync(event)
                topicChats.refresh()
            }
            is ChatEvent.SessionsChanged -> event.threadId?.takeIf { it == _state.value.threadId }?.let { id -> viewModelScope.launch { sessions.refresh(id) } }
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
            is ChatEvent.AdvisorStarted -> event.threadId
            is ChatEvent.AdvisorFinished -> event.threadId
            is ChatEvent.TurnEnd -> event.threadId
            is ChatEvent.Failed -> event.threadId
            is ChatEvent.ReplySoFar -> event.threadId
            else -> return false
        }
        return thread == s.threadId
    }

    /**
     * After a reconnect, or when frames were lost: what this phone missed is read. A reply still being written is asked for from its start,
     * since the words sent meanwhile never came here. One that finished stays on screen until its saved copy is in the list.
     */
    private suspend fun reconcile() {
        val s = _state.value
        val id = s.threadId ?: return
        val running = try { client.threads().running } catch (e: HqUnavailable) { return }
        if (id in running) askForReply(id)
        // What a dropped socket missed is a stretch at the end; the whole page is read only when that does not join up.
        loadMessages(id, recent = true)
        if (id !in running) endReply(id, s.live)
    }

    /** Takes [ended] off the screen, unless a newer reply has started in its place. */
    private fun endReply(id: String, ended: LiveReply?) {
        if (ended != null) _state.update { if (it.threadId == id && it.live === ended) it.copy(live = null) else it }
    }

    /** Asks HQ for the reply being written in [id], if that is the chat on screen and it is showing its newest messages. */
    private fun askForReply(id: String) {
        val s = _state.value
        if (s.threadId == id && !s.hasNewer) services.connection.resume(id)
    }

    private fun setDraft(text: String) {
        _state.update { it.copy(draft = text, wordFixes = if (text.isBlank()) emptyList() else it.wordFixes) }
        // The words of a message being edited are never kept as the draft: they would come back after a restart as if typed. The draft that was there is kept as it was.
        if (_state.value.editing == null) drafts.save(draftKey(_state.value.threadId), text)
    }

    /** Leaves an edit: the box goes back to the draft that was there before, and the old message's files go. */
    private fun leaveEdit(s: ChatUiState): ChatUiState =
        s.afterEdit(drafts.read(draftKey(s.threadId)))

    override fun onCleared() {
        dictation.release()
        drafts.flush()
        super.onCleared()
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
    private fun submit(text: String, replaceFrom: String?, files: List<Attachment>? = null, contexts: List<ContextRef>? = null, replyTo: String? = null, confirmed: Boolean = false, stayHere: Boolean = false) {
        val s = _state.value
        // A retry or a regenerate re-asks an old question and must leave what is being typed alone.
        val fromComposer = files == null && contexts == null
        val sendFiles = files ?: s.files.mapNotNull { it.uploaded }
        val sendContexts = contexts ?: s.contexts
        if (text.isBlank() && sendFiles.isEmpty()) return
        // Written on a topic's page, it goes into that topic's own chat, which answers beside the main one. A reply to one
        // message, or a phone that cannot reach HQ, keeps the old way: sent in the chat under it and filed in the topic.
        val page = s.topics.page
        if (page != null && !stayHere && s.topics.hasChats && fromComposer && replaceFrom == null && replyTo == null && s.replyingTo == null && s.connected && !s.offline) {
            sendInTopicChat(page.topic, text)
            return
        }
        // Viewing an old place: go to the latest first, so the reply never lands out of sight.
        if (s.hasNewer && replaceFrom == null) {
            // Held until HQ answers, so a second tap on Send meanwhile does not send the same words twice.
            if (gettingReady) return
            gettingReady = true
            viewModelScope.launch {
                val there = try { toLatest() } finally { gettingReady = false }
                if (there) submit(text, null, files, contexts, replyTo)
            }
            return
        }
        // An edit or a regenerate in the main chat deletes every later message, topics' included: the owner is told first.
        if (replaceFrom != null && !confirmed && s.topics.on && s.threadId != null && s.threadId == mainThreadId) {
            val sendNow = files ?: s.files.mapNotNull { it.uploaded }
            val ctx = contexts ?: s.contexts
            if (gettingReady) return
            gettingReady = true
            viewModelScope.launch {
                val impact = try { client.editImpact(s.threadId, replaceFrom) } catch (e: HqUnavailable) { null } finally { gettingReady = false }
                // A failed question sends on: the server's own guard still refuses what would drop topic messages.
                if (impact != null && impact.messages > 0) _state.update { it.copy(topics = it.topics.copy(drop = EditDrop(impact, replaceFrom, text, sendNow, ctx, fromComposer))) }
                else submit(text, replaceFrom, files, contexts, replyTo, confirmed = true)
            }
            return
        }
        val clientId = "local-${UUID.randomUUID()}"
        // An edit, a retry or a regenerate keeps the replaced message's marks on the server; a new message takes the composer's.
        // Written on a topic's page, a new message is filed in that topic (and its reply with it).
        val marks = if (replaceFrom != null) SendMarks(confirmDrop = confirmed && s.topics.on) else SendMarks(replyTo ?: s.replyingTo.takeIf { fromComposer }, s.offRecord, topic = s.topics.page?.topic?.id)
        // Offline, behind a running reply, or behind messages already waiting in this chat: it waits on the phone, in order.
        val waitingHere = outbox.all().any { it.threadId == s.threadId }
        if (replaceFrom == null && (s.offline || s.running || waitingHere)) {
            // The outbox keeps plain words only. An off-the-record message must never go out as an ordinary one, so it stays in the composer.
            if (marks.offRecord) return _state.update { it.copy(notice = Notice(getApplication<Application>().getString(R.string.chat_off_record_waits))) }
            if (marks.replyTo == null) {
                if (fromComposer) learnWords(text, offRecord = false)
                return queue(clientId, text, sendFiles, sendContexts, fromComposer, marks.topic, newStream = fromComposer && s.beside)
            }
        }
        if (!s.connected || s.running) {
            // A reply to one message cannot wait in line (the outbox keeps plain words). Send looked pressable, so say why nothing happened.
            if (marks.replyTo != null && fromComposer) _state.update { it.copy(notice = Notice(getApplication<Application>().getString(R.string.chat_reply_waits))) }
            return
        }
        pending += clientId
        lastQuestion = LastQuestion(s.threadId, text, sendFiles, sendContexts)
        val kept = if (replaceFrom == null) s.messages else s.messages.takeWhile { it.id != replaceFrom }
        if (fromComposer) { sentContexts[clientId] = sendContexts; sentFiles[clientId] = s.files; learnWords(text, marks.offRecord) }
        if (replaceFrom != null) sentReplace[clientId] = replaceFrom
        sentMarks[clientId] = marks
        val replaced = replaceFrom?.let { id -> s.messages.firstOrNull { it.id == id } }
        _state.update {
            val sent = it.copy(
                messages = kept + UiMessage(clientId, Speaker.User, text, sending = true, createdAt = Instant.now().toString(), files = sendFiles, replyTo = marks.replyTo ?: replaced?.replyTo, offRecord = marks.offRecord || replaced?.offRecord == true, topic = marks.topic),
                failed = false,
                editing = null,
                offerResult = null,
                hasNewer = false,
                focus = null,
                scrollToBottom = it.scrollToBottom + 1,
                composerSent = if (fromComposer) it.composerSent + 1 else it.composerSent,
            )
            // Sending an edit gives back the draft that was set aside; any other send empties the box.
            if (fromComposer) sent.copy(draft = if (replaceFrom != null) drafts.read(draftKey(s.threadId)) else "", contexts = emptyList(), files = emptyList(), replyingTo = null, wordFixes = emptyList()) else sent
        }
        if (fromComposer && replaceFrom == null) drafts.clear(draftKey(s.threadId))
        if (!services.connection.sendChat(withContext(text, sendContexts), s.threadId, clientId, replaceFrom, sendFiles, marks = marks)) markNotSent(clientId)
        else if (fromComposer) localOffers.maybeRepo(text)
    }

    private fun sendInTopicChat(ref: TopicRef, text: String) {
        if (movingToChat) return
        movingToChat = true
        viewModelScope.launch {
            val id = topicChats.threadOf(ref.id)
            movingToChat = false
            if (id == null) return@launch submit(text, null, stayHere = true)
            // The words, the files and the switch in the box move with the message. What was half typed in the topic's chat stays there.
            val box = _state.value
            val kept = drafts.read(draftKey(id))
            if (box.threadId != id) {
                drafts.clear(draftKey(box.threadId))
                openThread(id, chat = ref)
                _state.update { it.copy(draft = text, files = box.files, contexts = box.contexts, offRecord = box.offRecord) }
            } else {
                topics.closeTopic()
            }
            submit(text, null, stayHere = true)
            if (kept.isNotBlank() && kept != text) setDraft(kept)
        }
    }

    /** Shows a topic's own chat on this screen, making it on first use. */
    private fun openTopicChat(ref: TopicRef, at: String? = null) {
        if (_state.value.topics.chat?.id == ref.id) return if (at == null) topics.closeTopic() else topics.openTopic(ref, at)
        // A topic never written in has no chat yet: HQ makes one first, and the screen answers the tap meanwhile.
        val made = _state.value.topics.chats.any { it.id == ref.id && it.chat != null }
        if (!made) _state.update { it.copy(topics = it.topics.copy(opening = ref)) }
        viewModelScope.launch {
            val id = topicChats.threadOf(ref.id)
            if (!made) {
                // Left meanwhile, or another topic tapped: the owner is not pulled into this one.
                if (_state.value.topics.opening?.id != ref.id) return@launch
                _state.update { it.copy(topics = it.topics.copy(opening = null)) }
            }
            if (id == null) return@launch _state.update { it.copy(notice = Notice(getApplication<Application>().getString(R.string.topic_failed))) }
            openThread(id, chat = ref)
            if (at != null) topics.openTopic(ref, at)
            topicChats.refresh()
        }
    }

    /** A reply already being written in the chat just opened: HQ is asked for what it has so far. */
    private suspend fun resumeIfRunning(id: String) {
        val running = try { client.threads().running } catch (e: HqUnavailable) { return }
        if (id in running) askForReply(id)
    }

    private fun queue(clientId: String, text: String, files: List<Attachment>, contexts: List<ContextRef>, fromComposer: Boolean, topic: String? = null, newStream: Boolean = false) {
        val s = _state.value
        val entry = ChatOutbox.Entry(clientId, s.threadId, withContext(text, contexts), text, files, System.currentTimeMillis(), topic = topic, newStream = newStream)
        if (outbox.add(entry) == ChatOutbox.Added.Full) {
            _state.update { it.copy(notice = Notice(getApplication<Application>().getString(R.string.chat_outbox_full))) }
            return
        }
        pending += clientId
        _state.update {
            val sent = it.copy(failed = false, offerResult = null, scrollToBottom = it.scrollToBottom + 1, composerSent = if (fromComposer) it.composerSent + 1 else it.composerSent)
            if (fromComposer) sent.copy(draft = "", contexts = emptyList(), files = emptyList()) else sent
        }
        if (fromComposer) drafts.clear(draftKey(s.threadId))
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
                UiMessage(e.clientId, Speaker.User, e.text, files = e.files, queued = true, refused = e.failure, waited = e.waited(now), topic = e.topic, newStream = e.newStream)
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
     * A quick-reply button sends its text as the reply to its card. While a reply runs or HQ cannot be reached, a suggestion waits in
     * line like any message, so several can be tapped one after the other. An answer to a question goes into the field on that card
     * instead, as a message that waits cannot carry the card it answers.
     */
    private fun quickReply(cardId: String, text: String) {
        val s = _state.value
        val card = s.findMessage(cardId)?.takeIf { !it.id.startsWith("local-") } ?: return
        val open = s.connected && !s.running && !s.offline && outbox.all().none { it.threadId == s.threadId }
        when {
            card.quickKind == QuickKind.Next || (card.quickKind == QuickKind.Steps && !open) -> sendPrompt(text)
            s.connected && !s.running && !s.offline -> submit(text, replaceFrom = null, files = emptyList(), contexts = emptyList(), replyTo = cardId)
            // The words go after what is already typed; an edit in the box is ended first, so its old files do not travel with the answer.
            else -> _state.update { (if (it.editing != null) leaveEdit(it) else it).let { left -> left.copy(replyingTo = cardId, draft = draftWith(left.draft, text), focusDraft = left.focusDraft + 1) } }
        }
    }

    private fun sendPrompt(text: String) {
        submit(text, replaceFrom = null, files = emptyList(), contexts = emptyList())
    }

    /** A tap on a "now" pill: HQ is told, the pill goes, and its request is sent as the person's own message. */
    private fun pickNow(s: NowSuggestion) {
        answerNow(s, NowSuggestions.TAPPED)
        sendPrompt(s.prompt)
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

    /** What HQ has for the brief slot right now. Keeps the last answer when HQ is not reachable, and shows none from an HQ without the route. */
    private suspend fun refreshBrief() {
        val found = try { client.currentBrief() } catch (e: HqUnavailable) { return }
        _state.update { if (it.brief?.id == found?.id) it.copy(brief = found) else it.copy(brief = found, briefOpen = false, briefFailed = false, briefRefused = null) }
    }

    private fun toggleBrief() = _state.update { it.copy(briefOpen = !it.briefOpen) }

    private fun foldBrief() {
        val folded = !_state.value.briefFolded
        briefFold.write(folded)
        _state.update { it.copy(briefFolded = folded) }
    }

    /** The line that replaces the card for a few seconds; it clears itself unless a newer one took its place. */
    private fun showBriefReceipt(what: BriefReceipt, id: String) {
        val mine = BriefReceiptState(what, id)
        _state.update { it.copy(brief = null, briefOpen = false, briefBusy = false, briefFailed = false, briefRefused = null, briefReceipt = mine) }
        viewModelScope.launch {
            delay(Briefs.RECEIPT_MS)
            _state.update { if (it.briefReceipt == mine) it.copy(briefReceipt = null) else it }
            refreshBrief()
        }
    }

    /** Says why in HQ's own words when it gave any. A card HQ says is over was answered elsewhere or its day has ended, so it is read again and goes. */
    private fun briefTapFailed(e: Exception) {
        android.util.Log.w("ChatViewModel", "a tap on the brief did not go through", e)
        val hq = e as? HqUnavailable
        _state.update { it.copy(briefBusy = false, briefFailed = true, briefRefused = Briefs.whyFailed(hq?.status ?: 0, hq?.serverMessage)) }
        if (Briefs.isOver(hq?.status ?: 0)) viewModelScope.launch { refreshBrief() }
    }

    /** Got it, Later today or Skip today: HQ is told, and the card becomes one line with Undo. */
    private fun actOnBrief(act: String, what: BriefReceipt) {
        val brief = _state.value.brief ?: return
        if (_state.value.briefBusy) return
        _state.update { it.copy(briefBusy = true, briefFailed = false, briefRefused = null) }
        viewModelScope.launch {
            try {
                client.postJson("/api/briefs/${brief.id}/$act")
                showBriefReceipt(what, brief.id)
            } catch (e: Exception) { briefTapFailed(e) }
        }
    }

    private fun undoBrief() {
        val receipt = _state.value.briefReceipt ?: return
        _state.update { it.copy(briefReceipt = null) }
        viewModelScope.launch {
            try { client.postJson("/api/briefs/${receipt.id}/undo") } catch (e: Exception) { android.util.Log.w("ChatViewModel", "could not undo the brief", e) }
            refreshBrief()
        }
    }

    /**
     * Start on some tasks: HQ checks again that they can, and returns the one sentence to send. The sentence goes as the person's own
     * message, so the job card and its Allow still come first. A refusal is shown on the card, in HQ's words.
     */
    private fun startFromBrief(ids: List<String>) {
        val brief = _state.value.brief ?: return
        if (_state.value.briefBusy) return
        _state.update { it.copy(briefBusy = true, briefFailed = false, briefRefused = null) }
        viewModelScope.launch {
            try {
                val answer = client.postJson("/api/briefs/${brief.id}/kickoff", org.json.JSONObject().put("ids", org.json.JSONArray(ids)))
                val prompt = answer.optString("prompt").trim()
                if (answer.optBoolean("ok") && prompt.isNotEmpty()) {
                    showBriefReceipt(BriefReceipt.Started, brief.id)
                    sendPrompt(prompt)
                } else {
                    _state.update { it.copy(briefBusy = false, briefFailed = false, briefRefused = answer.optString("refused").ifBlank { null }) }
                }
            } catch (e: Exception) { briefTapFailed(e) }
        }
    }

    /** Tomorrow morning, or keep this task off the list for a few days. */
    private fun chooseOnBrief(task: String, choice: String) {
        val brief = _state.value.brief ?: return
        if (_state.value.briefBusy) return
        _state.update { it.copy(briefBusy = true, briefFailed = false, briefRefused = null) }
        viewModelScope.launch {
            try {
                client.postJson("/api/briefs/${brief.id}/suggestion", org.json.JSONObject().put("task", task).put("action", choice))
                showBriefReceipt(if (choice == "defer") BriefReceipt.Tomorrow else BriefReceipt.Dismissed, brief.id)
            } catch (e: Exception) { briefTapFailed(e) }
        }
    }

    private fun rowActOnBrief(act: String) {
        val brief = _state.value.brief ?: return
        if (_state.value.briefBusy) return
        _state.update { it.copy(briefBusy = true, briefFailed = false, briefRefused = null) }
        viewModelScope.launch {
            try {
                client.postJson("/api/briefs/${brief.id}/row-act", org.json.JSONObject().put("act", act))
                showBriefReceipt(BriefReceipt.Parked, brief.id)
            } catch (e: Exception) { briefTapFailed(e) }
        }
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
        markNotSent(clientId, TopicWords.rejectionRes(reason)?.let { getApplication<Application>().getString(it) } ?: reason)
        val replaced = sentReplace.remove(clientId)
        val tid = _state.value.threadId
        if (MessageSendState.shouldReloadOnReject(replaced, tid)) {
            viewModelScope.launch { loadMessages(tid!!) }
        }
    }

    /** Go ahead: the held edit is sent again, this time saying the owner saw what it removes. */
    private fun dropGo() {
        val d = _state.value.topics.drop ?: return
        _state.update { it.copy(topics = it.topics.copy(drop = null)) }
        submit(d.text, d.replaceFrom, d.files.takeIf { !d.fromComposer }, d.contexts.takeIf { !d.fromComposer }, confirmed = true)
    }

    /** Keep it as it is: nothing was sent and nothing changes. */
    private fun dropKeep() = _state.update { it.copy(topics = it.topics.copy(drop = null)) }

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
        val sent = services.connection.sendChat(withContext(msg.text, contexts), s.threadId ?: mainThreadId, messageId, replaceFrom, files, marks = sentMarks[messageId] ?: SendMarks(msg.replyTo, msg.offRecord, topic = msg.topic))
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
        // Run again replaces what is saved, so it needs HQ now: said, not left as a tap that did nothing.
        if (!s.connected) {
            _state.update { it.copy(pressed = null, notice = Notice(getApplication<Application>().getString(R.string.chat_regenerate_waits))) }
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
        if (_state.value.findMessage(id)?.takeIf { !it.id.startsWith("local-") } == null) return
        // Replying while an edit is open ends the edit: the old message's words must not go out as the reply.
        _state.update { leaveEdit(it).copy(pressed = null, replyingTo = id, focusDraft = it.focusDraft + 1) }
    }

    /** Stars a message at once and asks HQ; if HQ does not take it, the star goes back and a notice says so. */
    private fun star(id: String) {
        val s = _state.value
        val tid = s.threadId ?: return
        val m = s.findMessage(id) ?: return
        val want = !m.starred
        fun mark(on: Boolean) = _state.update { st -> st.mapMessages { if (it.id == id) it.copy(starred = on) else it } }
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

    /** The word at the end of the line at the bottom: Undo for a star or a topic change, Open for a note just saved. */
    private fun noticeAction() {
        val notice = _state.value.notice
        when {
            notice?.undoStar != null -> {
                _state.update { it.copy(notice = null) }
                // Only a message that is still starred is un-starred; one the person already took off is left alone.
                if (_state.value.findMessage(notice.undoStar)?.starred == true) star(notice.undoStar)
            }
            notice?.undoTopic != null -> {
                _state.update { it.copy(notice = null) }
                topicActions.undo(notice.undoTopic)
            }
            notice?.openNote != null -> {
                _state.update { it.copy(notice = null) }
                noteFiles.open(notice.openNote)
            }
            else -> Unit
        }
    }

    /** Keeps a message as a note in the Vault, named from its first heading or sentence; pressing it twice lands on the same note. */
    private fun saveToVault(id: String) {
        val m = _state.value.findMessage(id) ?: return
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
        val m = _state.value.findMessage(id) ?: return
        val app = getApplication<Application>()
        val title = ReplyText.title(m.text).ifBlank { app.getString(R.string.chat_save_default_title) }
        _state.update { it.copy(pressed = null) }
        // After what is already typed, never over it; the cursor goes to the box so the words can be read and changed.
        addToDraft(app.getString(R.string.chat_make_task_draft, title))
        focusComposer()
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
        if (topics.feeds(tid)) {
            if (!s.hasOlder || loadingOlder) return
            loadingOlder = true
            viewModelScope.launch { try { topics.loadOlder(tid) } finally { loadingOlder = false } }
            return
        }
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
     * latest stays one tap away. The main chat stays the main chat; a result in a topic's own chat opens as that topic, and one in an earlier
     * chat opens there, with the bar back to main.
     */
    fun openAt(threadId: String, messageId: String) {
        viewModelScope.launch {
            val topic = if (threadId == mainThreadId) null else topicChats.topicOf(threadId)
            var around: TopicsAround? = null
            val w = try {
                if (topics.feeds(threadId)) { around = topics.around(threadId, messageId); null }
                else client.messageWindow(threadId, messageId, WINDOW_SPAN, WINDOW_SPAN)
            } catch (e: HqUnavailable) {
                // A 423 shows the lock screen on its own (the client does it); a message that was rewound away is gone.
                val line = if (e.status == HTTP_NOT_FOUND) R.string.chat_result_gone else R.string.chat_result_failed
                if (e.status != HTTP_LOCKED) _state.update { it.copy(notice = Notice(getApplication<Application>().getString(line))) }
                return@launch
            }
            val found = around
            val stored = found?.view?.messages ?: w?.messages ?: return@launch
            val shown = OfferFlow.strip(stored.map(::toUi), _state.value.answeredOffers)
            if (_state.value.threadId != threadId) sessions.cancelPoll()
            _state.update {
                ChatPlace.landed(
                    it, threadId, mainThreadId, drafts.read(draftKey(threadId)), shown,
                    hasOlder = if (found != null) found.view.older != null else w?.hasOlder == true, hasNewer = if (found != null) found.view.newer != null else w?.hasNewer == true,
                    focus = Focus(messageId, ++focusCount, found?.itemId), topics = if (found != null) topics.placed(it.topics.copy(page = null, chat = null), found) else it.topics.copy(page = null, chat = topic, chatDetail = it.topics.chatDetail.takeIf { _ -> it.threadId == threadId }, chatPast = it.topics.chatPast.takeIf { _ -> it.threadId == threadId }),
                )
            }
            if (topic != null) readTopic(topic)
            mergeQueued()
            launch { sessions.refresh(threadId) }
            launch { resumeIfRunning(threadId) }
        }
    }

    /** The newest loaded message was reached in an old place: the next stretch below it is added, and at the end the chat is live again. */
    private fun loadNewer() {
        val s = _state.value
        val tid = s.threadId ?: return
        if (!s.hasNewer || loadingNewer) return
        if (topics.feeds(tid)) {
            loadingNewer = true
            viewModelScope.launch { try { if (topics.loadNewer(tid)) reconcile() } finally { loadingNewer = false } }
            return
        }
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
        if (topics.feeds(id)) {
            if (topics.loadLatest(id, fresh = true) == null) {
                _state.update { it.copy(notice = Notice(getApplication<Application>().getString(R.string.chat_result_failed))) }
                return false
            }
            _state.update { if (it.threadId != id) it else it.copy(focus = null, scrollToBottom = it.scrollToBottom + 1) }
            mergeQueued()
            viewModelScope.launch { resumeIfRunning(id) }
            return true
        }
        val page = try { client.messages(id) } catch (e: HqUnavailable) {
            _state.update { it.copy(notice = Notice(getApplication<Application>().getString(R.string.chat_result_failed))) }
            return false
        }
        val shown = OfferFlow.strip(page.sortedBy { it.createdAt }.map(::toUi), _state.value.answeredOffers)
        _state.update {
            if (it.threadId != id) it
            else it.copy(savedAtMs = null, messages = shown, hasOlder = page.size >= HqClient.MESSAGE_PAGE, hasNewer = false, focus = null, scrollToBottom = it.scrollToBottom + 1)
        }
        mergeQueued()
        // Its words were held back while an old place was open.
        viewModelScope.launch { resumeIfRunning(id) }
        return true
    }

    private fun stop() {
        stopThread(_state.value.threadId ?: return)
    }

    private fun stopThread(id: String) {
        val app = getApplication<Application>()
        // A dropped connection cannot carry the stop: say so, the button is still there to press again.
        val line = if (services.connection.stop(id)) "Stopped. What I had so far is kept." else app.getString(R.string.chat_stop_failed)
        _state.update { it.copy(notice = Notice(line)) }
    }

    private fun sendNow() {
        val id = _state.value.threadId ?: return
        // A dropped connection cannot carry it: the button stays, and the notice says why nothing happened.
        if (!services.connection.sendNow(id)) {
            _state.update { it.copy(notice = Notice(getApplication<Application>().getString(R.string.chat_stop_failed))) }
        }
    }

    private fun retry() {
        val last = _state.value.messages.lastOrNull { it.speaker == Speaker.User && !it.sending && !it.id.startsWith("local-") } ?: return
        // Run again needs HQ now: said, not left as a tap that did nothing.
        if (!_state.value.connected) return _state.update { it.copy(notice = Notice(getApplication<Application>().getString(R.string.chat_regenerate_waits))) }
        // What this phone remembers is used only for the question that failed. One that waited behind another reply, came from another
        // device or was sent before a restart is not remembered here: its own saved words and files are run again.
        val q = lastQuestion?.takeIf { it.threadId == _state.value.threadId && MessageSendState.isSame(it.text, last) }
        submit(q?.text ?: last.text, replaceFrom = last.id, files = q?.files ?: last.files, contexts = q?.contexts ?: emptyList())
    }

    /** Opens the one long chat at a message, from a note that says which turn wrote it. Nothing happens on an HQ that has no main chat yet. */
    fun openTurn(messageId: String) {
        val main = mainThreadId ?: return
        openAt(main, messageId)
    }

    /** There is one long chat, so "a new chat" is the main chat when HQ has one; a blank chat only on an HQ that has none. */
    private fun newChat() {
        val main = mainThreadId
        if (main != null) {
            if (_state.value.threadId != main) openThread(main)
            return
        }
        sessions.cancelPoll()
        _state.update {
            ChatUiState(connected = it.connected, draft = drafts.read(draftKey(null)), chats = it.chats, suggestions = it.suggestions, now = it.now, nowShowAt = it.nowShowAt, laterSupported = it.laterSupported, pillChoices = it.pillChoices, answeredOffers = it.answeredOffers, pillsCleared = it.pillsCleared, offline = it.offline, briefFolded = it.briefFolded)
        }
        mergeQueued()
    }

    /** Shows the chat [id]. One that is already open is not emptied and read again: it goes to its newest message, with the box as it is. */
    private fun openThread(id: String, chat: TopicRef? = null, job: StreamMark? = null) {
        if (_state.value.threadId == id) return showNewest(id)
        kept.leaving(_state.value)
        _state.update { kept.back(ChatPlace.opened(it, id, chat, mainThreadId, drafts.read(draftKey(id)), job)) }
        sessions.cancelPoll()
        mergeQueued()
        // Drawn from memory already: the newest stretch is all that needs reading, and it joins what is shown.
        val drawn = _state.value.messages.isNotEmpty()
        viewModelScope.launch { loadMessages(id, recent = drawn) }
        viewModelScope.launch { resumeIfRunning(id) }
        if (chat != null) readTopic(chat)
    }

    /** What a topic's chat shows besides its own messages. It works without either. */
    private fun readTopic(ref: TopicRef) {
        topicChats.readDetail(ref)
        viewModelScope.launch { topics.readPast(ref) }
    }

    private fun showNewest(id: String) {
        topics.closeTopic()
        viewModelScope.launch {
            if (_state.value.hasNewer) { toLatest(); return@launch }
            _state.update { it.copy(scrollToBottom = it.scrollToBottom + 1) }
            reconcile()
        }
    }

    /** The open chat read again (answered offers stay gone, see [OfferFlow.strip]). */
    fun reloadOpen() {
        viewModelScope.launch {
            // The topics switch may have changed, or HQ may have been updated: ask again before reading.
            topics.probe(force = true)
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

    /** The app went out of sight: when, kept on this phone only, so the fold line can say how long the owner was away. */
    fun left() {
        drafts.flush()
        awayPrefs.edit().putLong(AWAY_LEFT, System.currentTimeMillis()).apply()
    }

    /** After an update closed the app: the stretch of the chat the owner was reading comes back as soon as the chat knows its thread. */
    fun resumeAt(messageId: String) {
        viewModelScope.launch {
            // The saved copy names the chat before HQ has answered; the old place can only be read once it has.
            val id = kotlinx.coroutines.withTimeoutOrNull(RESUME_WAIT_MS) { _state.first { it.threadId != null && it.savedAtMs == null }.threadId } ?: return@launch
            openAt(id, messageId)
        }
    }

    /** The app came to the front. */
    fun returned() = topicActions.returned(awayPrefs.getLong(AWAY_LEFT, 0L).takeIf { it > 0L }, System.currentTimeMillis())

    fun focusComposer() = _state.update { it.copy(focusDraft = it.focusDraft + 1) }

    private fun focusServed() = _state.update { if (it.focusServed == it.focusDraft) it else it.copy(focusServed = it.focusDraft) }

    /** The app went out of sight, and came back: see [ComposerDictation.left]. */
    fun dictationLeft() = dictation.left()
    fun dictationReturned(locked: Boolean) = dictation.returned(locked)

    /** Send pressed while the microphone listens: the words are finished first, then the message goes as it would from Send. */
    private fun stopAndSend() {
        // A key that was already in the box and that the owner chose to send stays their choice; one that only shows up now is held.
        val guardedBefore = SecretGuard.find(_state.value.draft) != null
        dictation.finish {
            val s = _state.value
            if (s.canSend && (guardedBefore || SecretGuard.find(s.draft) == null)) send()
        }
    }

    /** True when the speech model is on the phone, so the microphone can dictate here and nothing goes off it. */
    fun canDictate(): Boolean = dictation.available()

    fun checkAssistantOffer() = localOffers.checkAssistant()

    /** Opens a chat a link names, but only one that is in the list: an unknown id would blank the open chat and send the next message to nothing. */
    fun openLinked(id: String) {
        if (_state.value.threadId == id) return openThread(id)
        if (_state.value.chats.any { it.id == id }) { openThread(id); return }
        viewModelScope.launch {
            refreshChats()
            if (_state.value.chats.any { it.id == id }) return@launch openThread(id)
            // A topic's chat is not in the list of chats: an alert's link finds it among the topics.
            val topic = topicChats.topicOf(id)
            if (topic != null) openThread(id, chat = topic) else _state.update { it.copy(notice = Notice(CHAT_GONE)) }
        }
    }

    /** A topic a link names by its id. An unknown one says so and leaves the list on screen. */
    fun openLinkedTopic(id: String) {
        viewModelScope.launch {
            var missing = R.string.topic_err_unknown_topic
            val ref = _state.value.topics.list.topics?.firstOrNull { it.id == id }?.ref
                ?: try { client.topicDetail(id)?.topic?.ref } catch (e: HqUnavailable) { missing = R.string.topic_failed; null }
            if (ref != null) openTopicChat(ref) else _state.update { it.copy(notice = Notice(getApplication<Application>().getString(missing))) }
        }
    }

    /**
     * Reads the newest messages. After a reply only a stretch at the end is new, so [recent] reads 30 instead of 100: each message carries the
     * steps and files of its turn, and the phone parses all of it. If the 30 do not join up with what is shown, the whole page is read.
     */
    private suspend fun loadMessages(id: String, recent: Boolean = false) {
        viewModelScope.launch { sessions.refresh(id) }
        // The main chat is read through the topic list when topics are on: its cards and markers stand where folded stretches were.
        if (id == mainThreadId) {
            topics.probe()
            topicChats.refresh()
        }
        if (topics.feeds(id)) {
            var view: String? = null
            val shown = topics.loadLatest(id, raw = { view = it }) ?: return
            _state.update { if (it.threadId != id) it else it.copy(savedAtMs = null) }
            keepCopy(id, view?.let { SavedChat.messagesOfView(it) })
            shown.mapNotNull { it.clientId }.forEach { cid ->
                pending -= cid
                sentContexts.remove(cid); sentFiles.remove(cid); sentReplace.remove(cid)
            }
            mergeQueued()
            return
        }
        var asked = if (recent) RECENT_PAGE else HqClient.MESSAGE_PAGE
        var rows: JSONArray? = null
        var page = try { client.messages(id, limit = asked, rows = { rows = it }) } catch (e: HqUnavailable) {
            // HQ may say the chat is gone; any failure keeps everything as it was.
            return
        }
        // More than a stretch of news: the short read does not reach what is already shown, so the whole page is read.
        if (recent && page.size >= asked && page.minByOrNull { it.createdAt }?.let { first -> _state.value.messages.none { m -> m.id == first.id } } == true) {
            asked = HqClient.MESSAGE_PAGE
            page = try { client.messages(id, rows = { rows = it }) } catch (e: HqUnavailable) { return }
        }
        keepCopy(id, rows)
        val pageLimit = asked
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
            val full = page.size >= pageLimit
            val merged = ChatReducer.mergeLatest(it.messages, shown, full)
            // A saved copy on screen never knew whether there is older history; the page just read does.
            it.copy(savedAtMs = null, messages = merged + unsaved, hasOlder = if (merged.size > shown.size && it.savedAtMs == null) it.hasOlder else full)
        }
        mergeQueued()
    }

    private fun toUi(m: StoredMessage) = UiMessage.saved(m.id, if (m.role == "user") Speaker.User else Speaker.Reply, m.content, m.tools, m.createdAt, spoken = m.spoken, offer = m.offer, clientId = m.clientId, stream = m.stream, replyFiles = m.files.map { Attachment(it.name, it.path, it.mime, it.size, it.note, it.fidelity) }, marks = Marks(m.replyTo, m.starredAt != null, m.offRecord), quickReplies = m.quickReplies, quickKind = m.quickKind, work = m.workMeta, settingsCards = m.settingsCards, taint = m.taint, advice = m.advice)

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
                if (offer.send && s.connected && !s.running) submit(offer.reply, replaceFrom = null, files = emptyList(), contexts = emptyList()) else addToDraft(offer.reply)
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


    /**
     * A question typed on a note's page: sent to the thread in use with that note attached, leaving the composer's own draft alone.
     * The message names the note on its first line, so the note's page finds it and its answer in the thread later on.
     */
    private fun askAboutNote(path: String, title: String, question: String) {
        submit(NoteAsks.askText(path, question), replaceFrom = null, files = emptyList(), contexts = listOf(ContextRef(ContextRef.Kind.Note, path, title)))
    }

    /** Opens the main chat and sends a message about [path] with the note attached as context. */
    fun sendAboutNote(path: String, title: String, question: String) {
        newChat()
        askAboutNote(path, title, question)
    }

    /** Puts these notes in the main chat's box as attachments, as "Ask HQ about these notes" does from search. */
    fun startChatWith(items: List<ContextRef>) {
        newChat()
        _state.update { it.copy(contexts = items.take(MAX_ATTACHED)) }
    }

    /** A topic found in search or in the Vault: its own chat, on the Topics tab. True for that; false on an HQ without topic chats, where it opens over the main chat. */
    fun showTopic(ref: TopicRef): Boolean {
        if (_state.value.topics.hasChats) {
            openTopicChat(ref)
            return true
        }
        val main = mainThreadId
        if (main != null && _state.value.threadId != main) openThread(main)
        topics.openTopic(ref, null)
        return false
    }

    /**
     * A message found on the Topics screen: the topic's own chat at that message when it was written there; else, for one said in the main
     * chat, everything said about the topic, open at it over the topic's chat. False on an HQ without topic chats, where that lies over the main chat.
     */
    fun openHit(hit: example.hq.spike.data.MessageHit): Boolean {
        val ref = hit.topic
        when {
            ref == null || isTopicChat(hit.threadId) -> openAt(hit.threadId, hit.messageId)
            _state.value.topics.hasChats -> openTopicChat(ref, at = hit.messageId)
            else -> {
                showTopic(ref)
                topics.openTopic(ref, hit.messageId)
            }
        }
        return _state.value.topics.hasChats
    }

    /** True when [threadId] is known to be a topic's own chat, which the Topics tab shows. */
    fun isTopicChat(threadId: String): Boolean = _state.value.topics.chats.any { it.chat?.threadId == threadId }

    /** Out of a topic's chat: this screen holds the main chat again, which is what the Chat tab shows. */
    fun leaveTopicChat() {
        val topics = _state.value.topics
        val open = topics.chat ?: topics.opening ?: return
        leftTopic = open
        _state.update { it.copy(topics = it.topics.copy(opening = null)) }
        if (topics.chat != null) backToMain()
    }

    /** The Topics tab is tapped from somewhere else: back into the topic that was left for it, if one was. */
    fun returnToTopic() {
        val left = leftTopic ?: return
        leftTopic = null
        if (_state.value.topics.chat != null || _state.value.topics.opening != null) return
        // Under the name it has now; a topic that was removed or merged away meanwhile leaves the list on screen.
        val now = _state.value.topics.chats.firstOrNull { it.id == left.id } ?: return
        openTopicChat(now.ref)
    }

    /** The owner asked for the list (the Topics tab again, or Back): the topic is left for good. */
    fun closeTopicChat() {
        leftTopic = null
        _state.update { it.copy(topics = it.topics.copy(opening = null)) }
        if (_state.value.topics.chat != null) backToMain()
    }

    /** A settled topic found in search comes back as a card at the latest place; the line at the bottom says so, with Undo. */
    fun bringBack(ref: TopicRef) {
        val main = mainThreadId
        if (main != null && _state.value.threadId != main) openThread(main)
        topicActions.act(done = { getApplication<Application>().getString(R.string.topic_done_bring_back, ref.name) }) { op -> client.bringTopicBack(ref.id, op) }
    }

    private fun backToMain() {
        mainThreadId?.let { openThread(it) }
    }

    private suspend fun openLatest() {
        // Beside each other: the history needs only the list, and none of these three should hold it up.
        viewModelScope.launch { refreshSuggestions() }
        viewModelScope.launch { refreshNow() }
        viewModelScope.launch { refreshBrief() }
        refreshChats()
        if (openedLatest) return
        val s = _state.value
        // The main chat when HQ has one, else the newest chat as before.
        val first = mainThreadId ?: s.chats.firstOrNull()?.id ?: return
        if (s.savedAtMs != null) {
            // The saved copy is on screen already: it is read again under the reader's eyes, without emptying the chat first.
            openedLatest = true
            if (first != s.threadId) openThread(first)
            // The chat link comes up a moment after HQ answers and reads the end of the chat then ([reconcile]), which takes the saved copy's
            // mark off. Reading it here as well did the same work twice while HQ is busiest starting, so this only steps in when that read did not come.
            else if (withTimeoutOrNull(LINK_WAIT_MS) { _state.first { it.savedAtMs == null || it.threadId != first } } == null) {
                loadMessages(first, recent = true)
                resumeIfRunning(first)
            }
        } else if (s.threadId == null && s.messages.isEmpty()) {
            openedLatest = true
            openThread(first)
            // Words and files that were put in the box while HQ was still starting go with it, after what was already typed there.
            if (s.draft.isNotBlank()) { addToDraft(s.draft); drafts.clear(draftKey(null)) }
            if (s.files.isNotEmpty() || s.contexts.isNotEmpty()) _state.update { it.copy(files = s.files, contexts = s.contexts) }
        }
    }

    /** The end of the main chat as last read, so an update or a restart opens on it instead of on nothing while HQ starts. */
    private fun showSavedChat() {
        val saved = savedChat.read() ?: return
        mainThreadId = saved.threadId
        val shown = saved.messages.map(::toUi)
        _state.update { it.copy(threadId = saved.threadId, savedAtMs = saved.atMs, messages = shown, draft = drafts.read(draftKey(saved.threadId))) }
        mergeQueued()
    }

    /** Keeps the newest messages of the main chat for next time. A main chat marked Private is not kept at all. */
    private fun keepCopy(threadId: String, rows: JSONArray?) {
        if (rows == null || threadId != mainThreadId) return
        val marked = _state.value.chats.any { it.id == threadId && it.isPrivate }
        viewModelScope.launch(Dispatchers.IO) { if (marked) savedChat.forget() else savedChat.write(threadId, rows) }
    }

    /** What the empty chat offers: HQ's own pick of what works here. Keeps the last answer when hq is not reachable. */
    private suspend fun refreshSuggestions() {
        val picked = try { client.capabilitySuggestions() } catch (e: HqUnavailable) { return }
        _state.update { it.copy(suggestions = picked, pillsCleared = false) }
    }

    /** Dictation has finished: offers what may have been misheard. Nothing changes until the owner taps. */
    private fun offerFixes(text: String, from: Int, to: Int) {
        viewModelScope.launch {
            val fixes = words.fixes(text, from, to)
            _state.update { it.copy(wordFixes = fixes) }
        }
    }

    private fun acceptFix(fix: WordFix, option: String) {
        val here = fix.placeIn(_state.value.draft) ?: return
        val text = _state.value.draft.replaceRange(here.start, here.end, option)
        // The cursor goes after the new word, not to the end of the box.
        _state.update { it.copy(draft = text, wordFixes = it.wordFixes - fix, dictation = it.dictation.copy(cursor = here.start + option.length, rev = it.dictation.rev + 1)) }
        setDraft(text)
    }

    private fun rejectFix(fix: WordFix, option: String) {
        words.reject(fix.heard, option)
        _state.update { it.copy(wordFixes = it.wordFixes.without(fix, option)) }
    }

    /** Keeps the owner's own words from what they send. Never from off the record, a private chat, or anything shaped like a key. */
    private fun learnWords(text: String, offRecord: Boolean) {
        val s = _state.value
        if (offRecord || SecretGuard.find(text) != null || s.chats.any { it.id == s.threadId && it.isPrivate }) return
        words.learn(text)
    }

    private fun topicNames(items: List<TopicItem>): List<String> = items.flatMap { item ->
        when (item) {
            is TopicItem.Msg -> listOfNotNull(item.topic?.name)
            is TopicItem.Card -> listOf(item.topic.name)
            is TopicItem.Marker -> listOf(item.topic.name)
            is TopicItem.TagHeader -> listOf(item.topic.name)
            is TopicItem.Group -> item.topics.map { it.name }
        }
    }.distinct()

    private suspend fun refreshChats() {
        val list = try { client.threads() } catch (e: HqUnavailable) { return }
        mainThreadId = list.mainThreadId
        if (list.threads.any { it.id == list.mainThreadId && it.isPrivate }) savedChat.forget()
        // The Home-hold sheet needs the main chat's id even when HQ is not answering, so it is kept.
        list.mainThreadId?.let { example.hq.spike.voice.MainChat.remember(getApplication(), it) }
        val spokenIds = SpokenThreads.all(getApplication())
        val rows = list.threads.map { t ->
            val group = ChatTime.group(t.updatedAt)
            val snippet = ChatPreview.snippet(t.preview) { n -> getApplication<Application>().resources.getQuantityString(R.plurals.chat_files, n, n) }
            val spoken = t.id in spokenIds
            val body = if (group == Group.Today && snippet.isNotEmpty()) "${ChatTime.age(t.updatedAt)} · $snippet" else snippet
            val subtitle = if (spoken) listOf(getApplication<Application>().getString(R.string.chat_spoken), body).filter { it.isNotEmpty() }.joinToString(" · ") else body
            ChatRow(t.id, t.title.ifBlank { ChatUiState.NEW_CHAT }, subtitle, isPrivate = t.isPrivate)
        }
        words.given("chats", list.threads.filterNot { it.isPrivate }.map { it.title })
        _state.update { s -> s.copy(chats = rows, earlier = s.threadId != null && mainThreadId != null && s.threadId != mainThreadId) }
    }

    private fun draftKey(threadId: String?) = threadId ?: NEW_CHAT_KEY

    private companion object {
        /** How many messages are read after a reply: the new ones are a few, and each carries its whole turn. */
        const val RECENT_PAGE = 30

        const val DRAFT_PREFS = "chat_drafts"

        /** How long a resumed place waits for the chat to learn its thread before it gives up and leaves the chat at the latest. */
        const val RESUME_WAIT_MS = 20_000L

        /** How long the saved copy waits for the chat link to read the chat before the list is read without it. */
        const val LINK_WAIT_MS = 4_000L
        const val AWAY_PREFS = "chat_away"
        const val AWAY_LEFT = "left_at"
        const val RESULT_MS = 6_000L
        const val HTTP_NOT_FOUND = 404
        const val HTTP_LOCKED = 423
        /** Neighbours shown on each side of a search result. */
        const val WINDOW_SPAN = 20
        const val NEW_CHAT_KEY = "new"
        const val MAX_ATTACHED = 10
        const val OFFER_SCHEDULED = "I will bring this back then."
        const val OFFER_NOT_SCHEDULED = "Couldn't schedule that. Try again."
        const val CHAT_GONE = "That chat is not in your list"
    }
}

/** [text] added after what is already typed, or alone when the field is empty; typing is never replaced. */
internal fun draftWith(now: String, text: String): String = if (now.isBlank()) text else now.trimEnd() + "\n\n" + text
