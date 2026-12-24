package example.hq.spike.ui.notes

import android.app.Application
import android.content.Context
import androidx.compose.ui.text.input.TextFieldValue
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import example.hq.spike.R
import example.hq.spike.data.ChatEvent
import example.hq.spike.data.HqClient
import example.hq.spike.data.HqServices
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.TopicRef
import example.hq.spike.data.folderTopics
import example.hq.spike.data.NoteChanged
import example.hq.spike.data.NoteNotFound
import example.hq.spike.measure.Counter
import example.hq.spike.measure.Counters
import example.hq.spike.ui.chat.NoteExporter
import example.hq.spike.ui.chat.Notice
import example.hq.spike.ui.chat.NoteSheet
import example.hq.spike.ui.chat.blocks.NoteRefs
import example.hq.spike.ui.chat.blocks.NoteText
import example.hq.spike.ui.shell.Undo
import kotlinx.coroutines.Job
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.filterIsInstance
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import org.json.JSONObject
import example.hq.spike.data.createTaskNamed
import example.hq.spike.data.archiveTask
import example.hq.spike.data.note
import example.hq.spike.data.notePathById
import example.hq.spike.data.vaultSignals
import example.hq.spike.data.countVaultHealthAgain
import example.hq.spike.data.fixVaultLinks
import example.hq.spike.data.setAsideVaultHealth
import example.hq.spike.data.undoVaultRepair
import example.hq.spike.data.vaultHealth
import example.hq.spike.data.markNoteSeen
import example.hq.spike.data.keepNote
import example.hq.spike.data.pinnedReport
import example.hq.spike.data.savedMessages
import example.hq.spike.data.messageText
import example.hq.spike.data.folders
import example.hq.spike.data.folderListing
import example.hq.spike.data.folderCounts
import example.hq.spike.data.moveNote
import example.hq.spike.data.createNote
import example.hq.spike.data.newMeetingNote
import example.hq.spike.data.deleteNote
import example.hq.spike.data.trash
import example.hq.spike.data.trashedText
import example.hq.spike.data.restoreNote
import example.hq.spike.data.restoreNoteTo
import example.hq.spike.data.saveNote
import example.hq.spike.data.pinned
import example.hq.spike.data.setPinned

/** Everything the Notes pages can ask for. */
class NotesActions(
    val onRefresh: () -> Unit = {},
    val onOpenFolder: (String) -> Unit = {},
    val onRetryFolder: () -> Unit = {},
    val onOpenNote: (String) -> Unit = {},
    val onBack: () -> Unit = {},
    val onNew: (String) -> Unit = {},
    val onNewMeeting: () -> Unit = {},
    val onEdit: () -> Unit = {},
    val onMenu: (Boolean) -> Unit = {},
    /** About this note: open it, close it, ask HQ again, and put back what HQ's last change replaced. */
    val onAbout: () -> Unit = {},
    val onAboutClose: () -> Unit = {},
    val onAboutRetry: () -> Unit = {},
    val onPutBack: () -> Unit = {},
    val onTogglePin: () -> Unit = {},
    val onMakeTask: () -> Unit = {},
    val onExport: () -> Unit = {},
    val onExportFormat: (example.hq.spike.ui.chat.ExportFormat) -> Unit = {},
    val onExportClose: () -> Unit = {},
    val onExportAgain: () -> Unit = {},
    val onNotice: (String) -> Unit = {},
    val onDismissNotice: () -> Unit = {},
    val onTitle: (String) -> Unit = {},
    val onText: (TextFieldValue) -> Unit = {},
    val onPreview: () -> Unit = {},
    val onChooseFolder: (Boolean) -> Unit = {},
    val onPickFolder: (String) -> Unit = {},
    val onSave: () -> Unit = {},
    val onSeeTheirs: () -> Unit = {},
    val onKeepBoth: () -> Unit = {},
    val onLeave: () -> Unit = {},
    val onKeepEditing: () -> Unit = {},
    val onDiscard: () -> Unit = {},
    val onDelete: () -> Unit = {},
    val onOpenTrash: () -> Unit = {},
    val onRetryTrash: () -> Unit = {},
    val onToggleTrashed: (String) -> Unit = {},
    val onRestore: (String) -> Unit = {},
    val onUndoDelete: () -> Unit = {},
    val onUndoExpire: () -> Unit = {},
    val onPoll: () -> Unit = {},
    val onKeep: () -> Unit = {},
    val onMoreFolders: (Boolean) -> Unit = {},
    val onNewSheet: (Boolean) -> Unit = {},
    val onPasteNew: (String) -> Unit = {},
    /** The Vault place is on screen (true) or left (false): the quiet dot clears while it is open. */
    val onShown: (Boolean) -> Unit = {},
    /** The note page being left reports how far it was scrolled (first visible item, offset), so Back can return to the same place. */
    val onScrolled: (String, Int, Int) -> Unit = { _, _, _ -> },
    val scrollOf: (String) -> Pair<Int, Int>? = { null },
    /** Reads the open note again, for when something outside the editor changed it (the suite's bar). */
    val onReload: () -> Unit = {},
    /** A dialog over the open note opened (true) or closed (false): while any is open a change made elsewhere waits, then the note reloads. */
    val onHoldReload: (Boolean) -> Unit = {},
    /** Opens the page that lists what the notes check found. */
    val onOpenHealth: () -> Unit = {},
    /** Opens the page listing the messages starred in the chat. */
    val onOpenStarred: () -> Unit = {},
    val onRetryStarred: () -> Unit = {},
    /** Shows or hides the whole text of one starred message (by message id). */
    val onToggleStarred: (String) -> Unit = {},
    /** Fixes these (by the ids the check named), or every certain fix when the list is empty. */
    val onHealthFix: (List<String>) -> Unit = {},
    /** Puts back the notes of one repair run. */
    val onHealthUndo: (String) -> Unit = {},
    /** Leaves what is here now alone, so only what is new counts. */
    val onHealthSetAside: () -> Unit = {},
    /** Counts what was set aside again. */
    val onHealthCountAgain: () -> Unit = {},
    /** A folder page's order: newest first, or A to Z. */
    val onSort: (FolderSort) -> Unit = {},
    /** The path bar's down-arrow sheet opens (true) or closes (false). */
    val onPathSheet: (Boolean) -> Unit = {},
    /** Move this note: the folder list, one step back from it, the folder picked, and the move itself. */
    val onMoveStart: () -> Unit = {},
    val onMoveBack: () -> Unit = {},
    val onMovePick: (String) -> Unit = {},
    val onMoveConfirm: () -> Unit = {},
    /** Previous or next in the folder: the page shows that note in place of this one, so Back still goes where you came from. */
    val onStep: (String) -> Unit = {},
    /** Opens the page of every pinned note, and unpins one there. */
    val onOpenPins: () -> Unit = {},
    val onUnpin: (String) -> Unit = {},
    /** A topic chip or a topic row: its page in the Vault. */
    val onOpenTopic: (TopicRef) -> Unit = {},
    val onAreaRetry: () -> Unit = {},
    val onAreaMore: () -> Unit = {},
    /** Takes a note out of the open topic, or stops a folder belonging to it. Each says so in the Undo line. */
    val onRemoveNote: (String) -> Unit = {},
    val onUnbindFolder: (String) -> Unit = {},
    /** Opens the sheet that adds a note (false) or a folder (true) to a topic: the path, then whether it is a folder. */
    val onTopicPick: (String, Boolean) -> Unit = { _, _ -> },
    val onTopicPickClose: () -> Unit = {},
    val onTopicChoose: (String) -> Unit = {},
    val onTopicCreate: (String) -> Unit = {},
)

class NotesViewModel(app: Application) : AndroidViewModel(app) {
    private val services = HqServices.get(app)
    private val client = services.client
    private val drafts = NoteDrafts(app.getSharedPreferences("note_drafts", Context.MODE_PRIVATE))
    private val _state = MutableStateFlow(NotesUi())
    val state: StateFlow<NotesUi> = _state
    private val topics = NotesTopics(app, client, _state, viewModelScope, ::push, ::reloadTop)
    private val exporter = NoteExporter(app, client, viewModelScope)
    private val about = NotesAbout(app, client, _state, viewModelScope, ::putBackDone)
    private var frozen = false
    private var undoJob: Job? = null
    private var slowJob: Job? = null
    private var visible = false
    private var knownNew: Set<String> = emptySet()

    private val scrolls = ScrollMemory()

    val actions = NotesActions(
        onRefresh = ::refresh, onOpenFolder = ::openFolder, onRetryFolder = ::retryFolder, onOpenNote = ::openNote,
        onBack = ::back, onNew = ::newNote, onNewMeeting = ::startMeeting, onEdit = ::edit, onMenu = { open -> _state.update { it.copy(menu = open) } },
        onTogglePin = ::togglePin, onMakeTask = ::makeTask,
        onAbout = about::open, onAboutClose = about::close, onAboutRetry = about::retry, onPutBack = about::putBack,
        onExport = { (_state.value.reader as? ReaderPhase.Ready)?.note?.let { n -> _state.update { it.copy(menu = false) }; exporter.choose(n.path, n.title, n.body) } },
        onExportFormat = exporter::start, onExportClose = exporter::close, onExportAgain = exporter::again,
        onNotice = { text -> _state.update { it.copy(notice = Notice(text)) } }, onDismissNotice = { _state.update { it.copy(notice = null) } },
        onTitle = { t -> edit { w -> NoteDrafts.titled(w, t).also(drafts::keep) } },
        onText = { t -> edit { w -> NoteDrafts.typed(w, t).also(drafts::keep) } },
        onPreview = { edit { it.copy(preview = !it.preview) } },
        onChooseFolder = { open -> edit { it.copy(chooser = open) } },
        onPickFolder = { f -> edit { it.copy(folder = f, chooser = false) } },
        onSave = ::save, onSeeTheirs = ::seeTheirs, onKeepBoth = ::keepBoth, onLeave = ::leave, onKeepEditing = { edit { it.copy(leaving = false) } }, onDiscard = ::discard,
        onDelete = ::deleteNote, onOpenTrash = ::openTrash, onRetryTrash = ::loadTrash, onToggleTrashed = ::toggleTrashed, onRestore = ::restoreTrashed, onUndoDelete = ::undo, onUndoExpire = { _state.update(VaultReducer::expired) }, onPoll = ::pollSignals,
        onKeep = ::keepChange, onMoreFolders = { open -> _state.update { it.copy(foldersOpen = open) } }, onNewSheet = { open -> _state.update { it.copy(newOpen = open) } }, onPasteNew = ::pasteNew, onShown = ::shown,
        onScrolled = scrolls::save, scrollOf = scrolls::restore,
        onReload = { (_state.value.top as? NotesRoute.Reader)?.let { loadReader(it.path) } },
        onHoldReload = ::holdReload,
        onOpenStarred = ::openStarred, onRetryStarred = ::loadStarred, onToggleStarred = ::toggleStarred,
        onOpenHealth = { push(NotesRoute.Health) }, onHealthFix = ::fixHealth, onHealthUndo = ::undoHealth,
        onHealthSetAside = ::setAsideHealth, onHealthCountAgain = ::countHealthAgain,
        onSort = ::setSort, onPathSheet = ::pathSheet, onMoveStart = ::moveStart, onMoveBack = ::moveBack, onMovePick = ::movePick, onMoveConfirm = ::moveConfirm,
        onStep = ::step, onOpenPins = { push(NotesRoute.Pins) }, onUnpin = ::unpin,
        onOpenTopic = topics::open, onAreaRetry = topics::retry, onAreaMore = topics::more, onRemoveNote = topics::removeNote, onUnbindFolder = topics::unbindFolder,
        onTopicPick = topics::pick, onTopicPickClose = topics::closePick, onTopicChoose = topics::choose, onTopicCreate = topics::create,
    )

    /** How many dialogs over the open note are up, and whether the note changed while one was. */
    private var holds = 0
    private var staleWhileHeld = false

    private val view = app.getSharedPreferences("vault_view", Context.MODE_PRIVATE)

    init {
        _state.update { it.copy(sort = FolderSort.entries.firstOrNull { s -> s.name == view.getString(SORT_KEY, null) } ?: FolderSort.Newest) }
        viewModelScope.launch { exporter.state.collect { e -> _state.update { it.copy(export = e) } } }
        viewModelScope.launch { services.connection.events.filterIsInstance<ChatEvent.NoteEdited>().collect { noteEdited(it.path) } }
        viewModelScope.launch { services.status.filter { it == example.hq.spike.data.Connection.Connected }.collect { if (!frozen) hqIsBack() } }
    }

    /** The pages that could not be read say they will open when HQ is back. This is HQ being back: whatever is missing on screen is asked for again. */
    private fun hqIsBack() {
        val s = _state.value
        when (val page = VaultReducer.unread(s)) {
            is NotesRoute.Reader -> loadReader(page.path)
            is NotesRoute.Folder -> loadFolder(page.path)
            NotesRoute.Trash -> loadTrash()
            NotesRoute.Starred -> loadStarred()
            else -> Unit
        }
        if (s.offline || s.error) refresh()
    }

    private fun holdReload(on: Boolean) {
        if (on) { holds++; return }
        holds = (holds - 1).coerceAtLeast(0)
        if (holds == 0 && staleWhileHeld) {
            staleWhileHeld = false
            (_state.value.top as? NotesRoute.Reader)?.let { quietReload(it.path) }
        }
    }

    /** hq says the note at [path] was written. If it is the one being read, it is read again without leaving the page. */
    private fun noteEdited(path: String) {
        val top = _state.value.top as? NotesRoute.Reader ?: return
        if (top.path != path || _state.value.reader !is ReaderPhase.Ready) return
        if (holds > 0) staleWhileHeld = true else quietReload(path)
    }

    /** Swaps the open note's text for what hq has now, keeping the page, its scroll place and every dialog as they are. */
    private fun quietReload(path: String) {
        viewModelScope.launch {
            val body = try { client.note(path) } catch (e: NoteNotFound) { return@launch } catch (e: HqUnavailable) { return@launch }
            _state.update { s ->
                val ready = s.reader as? ReaderPhase.Ready
                if (s.top != NotesRoute.Reader(path) || ready == null || (body.hash != null && ready.note.hash == body.hash && ready.note.topics == body.topics)) s
                else s.copy(reader = ready.copy(note = ready.note.copy(body = body.content, truncated = body.truncated, hash = body.hash, writtenBy = body.writtenBy, review = body.review, why = body.why, tags = body.tags, topics = body.topics, turn = body.turn)))
            }
        }
    }

    /** Draws a fixed state for checking the pages against the design with no hq. */
    fun freeze(fixed: NotesUi) {
        frozen = true
        _state.value = fixed
    }

    private fun push(route: NotesRoute) = _state.update { it.copy(stack = it.stack + route, menu = false, about = null) }

    private fun back() {
        val w = _state.value.write
        if (_state.value.top is NotesRoute.Write && w != null && w.dirty && !w.leaving) { edit { it.copy(leaving = true) }; return }
        popNow()
    }

    private fun popNow() {
        _state.update { s -> s.copy(stack = s.stack.dropLast(1), menu = false, about = null, write = if (s.top is NotesRoute.Write) null else s.write, fromChat = s.fromChat && s.stack.size > 1) }
        // The folder and the note each have one slot, so the page now showing is loaded again rather than left as the one just closed.
        when (val top = _state.value.top) {
            is NotesRoute.Folder -> if (_state.value.folder?.path != top.path) loadFolder(top.path)
            is NotesRoute.Reader -> if ((_state.value.reader as? ReaderPhase.Ready)?.note?.path != top.path) loadReader(top.path)
            is NotesRoute.Topic -> if (_state.value.area?.ref?.id != top.ref.id) topics.loadArea(top.ref)
            else -> {}
        }
        if (_state.value.stack.isEmpty()) refresh()
    }

    /** Closes every page, as when a result is sent to a chat. */
    fun closeAll() = _state.update { it.copy(stack = emptyList(), write = null, menu = false, about = null, fromChat = false) }

    fun refresh() {
        if (frozen) return
        if (!_state.value.loaded && slowJob == null) {
            slowJob = viewModelScope.launch {
                delay(VaultRules.SLOW_MS)
                _state.update { if (it.loaded) it else it.copy(slow = true) }
            }
        }
        topics.loadRow()
        checkExplainSkill()
        viewModelScope.launch {
            var status = 0
            suspend fun <T> guard(call: suspend () -> T): T? = try { call() } catch (e: HqUnavailable) { status = if (status == 0) e.status else status; null }
            val signals = async { guard { client.vaultSignals() } }
            val pinned = async { guard { client.pinnedReport() } }
            val folders = async { guard { client.folders() } }
            val trash = async { guard { client.trash().first.size } }
            val health = async { guard { client.vaultHealth() } }
            val matters = async { openMatters() }
            val saved = async { guard { client.savedMessages() } }
            val sig = signals.await()
            val pin = pinned.await()
            val fol = folders.await()
            val tr = trash.await()
            val checked = VaultHealthParse.from(health.await())
            val mattersNow = matters.await()
            val savedNow = saved.await()
            slowJob?.cancel()
            // Worked out here, not inside the update below: an update can run twice and must give the same answer.
            val fresh = sig?.let { freshAfter(it) } ?: false
            _state.update {
                if (sig == null && pin == null && fol == null) it.copy(loaded = true, slow = false, offline = VaultRules.isOffline(status), error = !VaultRules.isOffline(status))
                else {
                    val base = if (sig != null) VaultReducer.signals(it, sig.recent, sig.hasNew, VaultRules.dotCleared(visible, fresh, it.dotCleared)) else it
                    base.copy(loaded = true, slow = false, offline = false, error = false, pinned = pin?.notes ?: it.pinned, pinReads = pin?.let { r -> PinReads(r.cap, r.reads.filterNot { read -> read.listed }) } ?: it.pinReads, folders = fol ?: it.folders, trashCount = tr ?: it.trashCount, health = checked ?: it.health,
                        matters = if (mattersNow is Matters.Unknown) it.matters else (mattersNow as? Matters.Count)?.n,
                        starred = if (savedNow == null) it.starred else it.starred.copy(items = savedNow, loaded = true, failed = false))
                }
            }
        }
    }

    /** What reading the open matters note found. */
    private sealed interface Matters {
        data class Count(val n: Int) : Matters
        data object None : Matters
        data object Unknown : Matters
    }

    private suspend fun openMatters(): Matters = try {
        Matters.Count(VaultRules.openMatters(client.note(VaultRules.MATTERS_PATH).content))
    } catch (e: NoteNotFound) {
        Matters.None
    } catch (e: HqUnavailable) {
        Matters.Unknown
    }

    private fun openStarred() {
        push(NotesRoute.Starred)
        loadStarred()
    }

    private fun loadStarred() {
        viewModelScope.launch {
            val items = try { client.savedMessages() } catch (e: HqUnavailable) { null }
            _state.update { s ->
                if (items == null) s.copy(starred = s.starred.copy(loaded = true, failed = s.starred.items.isEmpty()))
                else s.copy(starred = s.starred.copy(loaded = true, failed = false, items = items))
            }
        }
    }

    /** Shows the whole message under its row, or folds it away again. The list holds only the start of each. */
    private fun toggleStarred(messageId: String) {
        val view = _state.value.starred
        if (messageId in view.open) {
            _state.update { it.copy(starred = it.starred.copy(open = it.starred.open - messageId)) }
            return
        }
        val item = view.items.firstOrNull { it.messageId == messageId } ?: return
        if (messageId in view.busy) return
        val app = getApplication<Application>()
        _state.update { it.copy(starred = it.starred.copy(busy = it.starred.busy + messageId)) }
        viewModelScope.launch {
            try {
                // Gone (a rewound chat) leaves the start the list already has.
                val text = client.messageText(item.threadId, item.messageId) ?: item.preview
                _state.update { it.copy(starred = it.starred.copy(open = it.starred.open + (messageId to text), busy = it.starred.busy - messageId)) }
            } catch (e: HqUnavailable) {
                _state.update { it.copy(starred = it.starred.copy(busy = it.starred.busy - messageId), notice = Notice(app.getString(R.string.vault_starred_open_failed))) }
            }
        }
    }

    /** The cheap poll: only the signals, so the dot can come up while the owner is elsewhere. The lists and the Trash are read when Vault opens. */
    fun pollSignals() {
        if (frozen) return
        viewModelScope.launch {
            val sig = try { client.vaultSignals() } catch (e: HqUnavailable) { return@launch }
            val fresh = freshAfter(sig)
            _state.update { VaultReducer.signals(it, sig.recent, sig.hasNew, VaultRules.dotCleared(visible, fresh, it.dotCleared)) }
        }
    }

    /** Whether the answer names a marked note the phone had not heard of; remembers what it named. */
    private fun freshAfter(sig: HqClient.VaultSignals): Boolean {
        val keys = VaultRules.markedPaths(sig.recent)
        val fresh = VaultRules.hasFresh(knownNew, keys)
        knownNew = keys
        return fresh
    }

    private fun shown(open: Boolean) {
        visible = open
        // A sheet belongs to the place: leaving Vault closes them, so coming back does not show a stale one.
        _state.update { if (open) it.copy(dotCleared = true) else it.copy(newOpen = false, foldersOpen = false) }
    }

    /** Opens a folder page; a link by `hq://vault/folder/...` lands here. */
    fun openFolder(path: String) {
        if (_state.value.top == NotesRoute.Folder(path)) return
        push(NotesRoute.Folder(path))
        loadFolder(path)
    }

    /** The folder page on screen asks HQ again, after it said HQ did not answer. */
    private fun retryFolder() {
        (_state.value.top as? NotesRoute.Folder)?.let { loadFolder(it.path) }
    }

    private fun loadFolder(path: String) {
        _state.update { it.copy(folder = FolderView(path)) }
        viewModelScope.launch {
            // The topics are asked beside the listing; a failed ask only means no chip.
            val inTopics = async { try { client.folderTopics(path) } catch (e: HqUnavailable) { null } }
            val listing = try { client.folderListing(path) } catch (e: HqUnavailable) { null }
            val chips = inTopics.await()
            _state.update { s ->
                if ((s.folder?.path) != path) s
                else s.copy(folder = FolderView(path, listing?.folders.orEmpty(), listing?.notes.orEmpty(), loading = false, mtimes = listing?.mtimes.orEmpty(), topics = chips, failed = listing == null), offline = s.offline || listing == null)
            }
        }
    }

    /** Opens a note on its own page; a link inside a note pushes another. */
    fun openNote(path: String) {
        // A link or a pin that names a folder opens the folder, not the note-gone page.
        VaultNav.asFolder(path, _state.value.folders)?.let { openFolder(it); return }
        if (_state.value.top == NotesRoute.Reader(path)) return
        scrolls.forget(path)
        push(NotesRoute.Reader(path))
        loadReader(path)
    }

    /** Opens a topic's page in the Vault, as a `#tag` search result asks. */
    fun openTopic(ref: example.hq.spike.data.TopicRef) = topics.open(ref)

    /** Opens a note the chat pointed at: its bar offers Chat, which goes back to the same place in the thread. */
    fun openFromChat(path: String) {
        _state.update { it.copy(fromChat = it.stack.isEmpty()) }
        openNote(path)
    }

    /** Opens the note a `hq://notes/n/{id}` link names, wherever it lives now; an unknown id shows the gone page. */
    fun openNoteById(id: String) {
        viewModelScope.launch {
            val phase = try {
                openNote(client.notePathById(id))
                return@launch
            } catch (e: NoteNotFound) {
                ReaderPhase.Gone
            } catch (e: HqUnavailable) {
                ReaderPhase.Failed
            }
            push(NotesRoute.Reader(UNKNOWN_NOTE))
            _state.update { if (it.top == NotesRoute.Reader(UNKNOWN_NOTE)) it.copy(reader = phase) else it }
        }
    }

    private fun loadReader(path: String, stepping: Boolean = false) {
        // A link by id that named no note has no path to ask HQ for.
        if (path == UNKNOWN_NOTE) {
            _state.update { if (it.top == NotesRoute.Reader(path)) it.copy(reader = ReaderPhase.Gone) else it }
            return
        }
        _state.update { it.copy(reader = ReaderPhase.Loading) }
        checkExplainSkill()
        viewModelScope.launch {
            // Asked for beside the note and not waited on: HQ reads every pinned note to answer, and only the menu's Pin word needs it.
            val pins = async { try { client.pinned() } catch (e: HqUnavailable) { null } }
            val phase = try {
                val body = client.note(path)
                val sheet = sheetOf(body, _state.value.pinned.any { it.path == body.path })
                if (body.review == "new") markSeen(body.path)
                val edited = (_state.value.recent + _state.value.pinned).firstOrNull { it.path == body.path }?.let { NoteTime.edited(it.mtime) }.orEmpty()
                ReaderPhase.Ready(sheet, edited)
            } catch (e: NoteNotFound) {
                ReaderPhase.Gone
            } catch (e: HqUnavailable) {
                ReaderPhase.Failed
            }
            _state.update { if (it.top == NotesRoute.Reader(path)) it.copy(reader = phase) else it }
            if (phase !is ReaderPhase.Ready) return@launch
            loadNearby(path, stepping)
            val pinned = pins.await() ?: return@launch
            _state.update { s ->
                val now = s.reader as? ReaderPhase.Ready
                // A pin tapped while HQ was still answering stands.
                if (now == null || now.note.path != phase.note.path || now.note.pinned != phase.note.pinned) s
                else s.copy(reader = now.copy(note = now.note.copy(pinned = now.note.path in pinned)))
            }
        }
    }

    /** The notes beside the open one, for previous and next. A failure only means the row is not drawn. */
    private suspend fun loadNearby(path: String, stepping: Boolean) {
        val folder = VaultNav.folderOf(path)
        if (folder.isEmpty()) { _state.update { it.copy(nearby = null) }; return }
        // Stepping to the next note of the same folder: the list already in hand is the one to follow.
        if (stepping && _state.value.nearby?.path == folder) return
        val listing = try { client.folderListing(folder) } catch (e: HqUnavailable) { null }
        _state.update { s ->
            if ((s.top as? NotesRoute.Reader)?.path != path) s
            else s.copy(nearby = listing?.let { FolderView(folder, it.folders, it.notes, loading = false, mtimes = it.mtimes) })
        }
    }

    private fun setSort(sort: FolderSort) {
        view.edit().putString(SORT_KEY, sort.name).apply()
        _state.update { it.copy(sort = sort) }
    }

    /** Previous or next: this page shows the other note, so Back still returns to where the owner came from. */
    private fun step(path: String) {
        if (_state.value.top !is NotesRoute.Reader) return
        scrolls.forget(path)
        _state.update { s -> s.copy(stack = s.stack.dropLast(1) + NotesRoute.Reader(path), menu = false, about = null, pathSheet = null) }
        loadReader(path, stepping = true)
    }

    // ------------------------------------------------------------ path sheet and move

    private fun pathSheet(open: Boolean) {
        if (!open) { _state.update { it.copy(pathSheet = null) }; return }
        _state.update { it.copy(pathSheet = PathSheetView()) }
        viewModelScope.launch {
            val counts = try { client.folderCounts() } catch (e: HqUnavailable) { null }
            _state.update { s -> s.pathSheet?.let { s.copy(pathSheet = it.copy(counts = counts, failed = counts == null)) } ?: s }
        }
    }

    private fun sheet(change: (PathSheetView) -> PathSheetView) = _state.update { s -> s.pathSheet?.let { s.copy(pathSheet = change(it)) } ?: s }

    private fun moveStart() = sheet { it.copy(moving = true, pick = null) }

    /** One step back: from the chosen folder to the list, from the list to the sheet. */
    private fun moveBack() = sheet { if (it.pick != null) it.copy(pick = null) else it.copy(moving = false) }

    /** The note is asked about first (a dry run), so the owner reads how many notes link to it before it moves. */
    private fun movePick(folder: String) {
        val note = (_state.value.reader as? ReaderPhase.Ready)?.note ?: return
        if (folder == VaultNav.folderOf(note.path)) return
        sheet { it.copy(pick = MovePick(folder)) }
        viewModelScope.launch {
            try {
                val report = client.moveNote(note.path, movedPath(note.path, folder), dryRun = true)
                sheet { v -> if (v.pick?.folder == folder) v.copy(pick = MovePick(folder, report.referrers)) else v }
            } catch (e: HqUnavailable) {
                sheet { it.copy(pick = null) }
                _state.update { it.copy(notice = Notice(getApplication<Application>().getString(R.string.vault_move_failed))) }
            }
        }
    }

    private fun movedPath(path: String, folder: String) = folder.trimEnd('/') + "/" + path.substringAfterLast('/')

    private fun moveConfirm() {
        val note = (_state.value.reader as? ReaderPhase.Ready)?.note ?: return
        val pick = _state.value.pathSheet?.pick ?: return
        if (_state.value.pathSheet?.busy == true) return
        sheet { it.copy(busy = true) }
        val app = getApplication<Application>()
        viewModelScope.launch {
            try {
                val report = client.moveNote(note.path, movedPath(note.path, pick.folder), dryRun = false)
                _state.update { s ->
                    // The folder page under this one is out of date: dropping it makes Back load it again.
                    val moved = s.copy(pathSheet = null, folder = null, nearby = null, stack = s.stack.dropLast(1) + NotesRoute.Reader(report.to))
                    VaultReducer.pend(moved, PendingUndo.NoteMoved(note.path, report.to))
                }
                loadReader(report.to)
                refresh()
            } catch (e: HqUnavailable) {
                sheet { it.copy(busy = false, pick = null) }
                _state.update { it.copy(notice = Notice(app.getString(R.string.vault_move_failed))) }
            }
        }
    }

    private fun unpin(path: String) {
        val app = getApplication<Application>()
        viewModelScope.launch {
            try {
                client.setPinned(path, false)
                _state.update { s -> s.copy(pinned = s.pinned.filterNot { it.path == path }, notice = Notice(app.getString(R.string.notes_unpinned))) }
            } catch (e: HqUnavailable) {
                _state.update { it.copy(notice = Notice(app.getString(R.string.notes_pin_no_reply))) }
            }
        }
    }


    private fun togglePin() {
        val ready = _state.value.reader as? ReaderPhase.Ready ?: return
        val pin = !ready.note.pinned
        _state.update { it.copy(menu = false) }
        viewModelScope.launch {
            try {
                client.setPinned(ready.note.path, pin)
                _state.update { s -> s.copy(reader = ready.copy(note = ready.note.copy(pinned = pin)), notice = Notice(getApplication<Application>().getString(if (pin) example.hq.spike.R.string.notes_pinned else example.hq.spike.R.string.notes_unpinned))) }
            } catch (e: HqUnavailable) {
                _state.update { it.copy(notice = Notice(getApplication<Application>().getString(example.hq.spike.R.string.notes_pin_no_reply))) }
            }
        }
    }

    /**
     * A task in the Inbox that points at this note, named with the note's title. It is added at once and said in an Undo
     * snackbar ("Task added. Undo") for 10 seconds, so a stray tap costs nothing. The same note twice answers with the
     * first task, so a second tap adds nothing and the line says so.
     */
    private fun makeTask() {
        val note = (_state.value.reader as? ReaderPhase.Ready)?.note ?: return
        val app = getApplication<Application>()
        _state.update { it.copy(menu = false) }
        viewModelScope.launch {
            try {
                val (already, id) = client.createTaskNamed(noteTaskBody(note.path, note.title))
                if (already || id == null) _state.update { it.copy(notice = Notice(app.getString(R.string.notes_has_task))) }
                else _state.update { VaultReducer.pend(it, PendingUndo.TaskAdded(id, note.path)) }
            } catch (e: HqUnavailable) {
                _state.update { it.copy(notice = Notice(app.getString(if (e.status == 0) R.string.notes_task_no_reply else R.string.notes_task_failed))) }
            }
        }
    }

    /** The owner opened a note HQ filed: it stops being new, here and on HQ. */
    private fun markSeen(path: String) {
        _state.update { VaultReducer.seen(it, path) }
        viewModelScope.launch {
            try { client.markNoteSeen(path); refreshDot() } catch (e: HqUnavailable) { /* the mark stays; it clears the next time the note opens */ }
        }
    }

    private suspend fun refreshDot() {
        val sig = try { client.vaultSignals() } catch (e: HqUnavailable) { return }
        val fresh = freshAfter(sig)
        _state.update { VaultReducer.signals(it, sig.recent, sig.hasNew, VaultRules.dotCleared(visible, fresh, it.dotCleared)) }
    }

    /** Keep: the owner accepts what HQ changed, and the bar goes. */
    private fun keepChange() {
        val ready = _state.value.reader as? ReaderPhase.Ready ?: return
        val app = getApplication<Application>()
        viewModelScope.launch {
            try {
                client.keepNote(ready.note.path)
                _state.update { s ->
                    val now = s.reader as? ReaderPhase.Ready
                    val seen = VaultReducer.seen(s, ready.note.path)
                    if (now?.note?.path == ready.note.path) seen.copy(reader = now.copy(note = now.note.copy(review = null))) else seen
                }
                refreshDot()
            } catch (e: HqUnavailable) {
                _state.update { it.copy(notice = Notice(app.getString(R.string.vault_keep_failed))) }
            }
        }
    }

    /** HQ's change was put back: the Changed mark goes and the earlier text is read. */
    private fun putBackDone(path: String) {
        _state.update { VaultReducer.seen(it, path) }
        quietReload(path)
        viewModelScope.launch { refreshDot() }
    }

    /** Paste: the clipboard text becomes a note in the Inbox folder and opens. */
    private fun pasteNew(text: String) {
        val app = getApplication<Application>()
        _state.update { it.copy(newOpen = false) }
        if (text.isBlank()) {
            _state.update { it.copy(notice = Notice(app.getString(R.string.vault_paste_empty))) }
            return
        }
        viewModelScope.launch {
            try {
                val path = client.createNote(INBOX, firstLine(text), text)
                openNote(path)
                refresh()
            } catch (e: HqUnavailable) {
                _state.update { it.copy(notice = Notice(app.getString(R.string.vault_paste_failed))) }
            }
        }
    }

    /** Reads the page on top again (and the home row) after a change made from a topic's page or a note's chips. */
    private fun reloadTop() {
        when (val t = _state.value.top) {
            is NotesRoute.Topic -> topics.loadArea(t.ref, quiet = true)
            is NotesRoute.Reader -> quietReload(t.path)
            is NotesRoute.Folder -> loadFolder(t.path)
            else -> Unit
        }
        topics.loadRow()
        checkExplainSkill()
    }

    /** After a delete or a restore: the home lists and the folder showing behind the page are out of date. */
    private fun reloadBehind() {
        refresh()
        (_state.value.top as? NotesRoute.Folder)?.let { loadFolder(it.path) }
    }

    private fun deleteNote() {
        val ready = _state.value.reader as? ReaderPhase.Ready ?: return
        _state.update { it.copy(menu = false) }
        val app = getApplication<Application>()
        viewModelScope.launch {
            try {
                val trashPath = client.deleteNote(ready.note.path)
                Counters.get(app).bump(Counter.UndoNoteDeleted, 1)
                undoJob?.cancel()
                _state.update { VaultReducer.pend(it, PendingUndo.NoteDeleted(trashPath)) }
                popNow()
                reloadBehind()
            } catch (e: HqUnavailable) {
                _state.update { it.copy(notice = Notice(app.getString(R.string.note_delete_failed))) }
            }
        }
    }

    /** Undo takes back exactly the action the snackbar named: a task is archived, a deleted note comes out of the Trash, never the other way round. */
    private fun undo() {
        val (what, cleared) = VaultReducer.undone(_state.value)
        if (what == PendingUndo.None) return
        undoJob?.cancel()
        undoJob = null
        _state.value = cleared
        val app = getApplication<Application>()
        viewModelScope.launch {
            try {
                when (what) {
                    is PendingUndo.TaskAdded -> {
                        client.archiveTask(what.id)
                        _state.update { it.copy(notice = Notice(app.getString(R.string.vault_task_removed))) }
                    }
                    is PendingUndo.NoteDeleted -> {
                        client.restoreNote(what.trashPath)
                        Counters.get(app).bump(Counter.UndoNoteDeleted, 0)
                        _state.update { it.copy(notice = Notice(app.getString(R.string.note_restored))) }
                        reloadBehind()
                    }
                    is PendingUndo.NoteMoved -> {
                        client.moveNote(what.to, what.from, dryRun = false)
                        _state.update { s ->
                            val here = s.top == NotesRoute.Reader(what.to)
                            s.copy(folder = null, nearby = null, stack = if (here) s.stack.dropLast(1) + NotesRoute.Reader(what.from) else s.stack, notice = Notice(app.getString(R.string.vault_move_undone)))
                        }
                        if (_state.value.top == NotesRoute.Reader(what.from)) loadReader(what.from)
                        refresh()
                    }
                    is PendingUndo.TopicChange -> topics.undo(what.event)
                    PendingUndo.None -> Unit
                }
            } catch (e: HqUnavailable) {
                _state.update { it.copy(notice = Notice(app.getString(when (what) { is PendingUndo.TaskAdded -> R.string.vault_task_not_removed; is PendingUndo.NoteMoved -> R.string.vault_move_not_undone; else -> R.string.trash_restore_failed }))) }
            }
        }
    }

    /** Fixes the links HQ is sure about, or just the named ones. The answer carries the check as it reads afterwards. */
    private fun fixHealth(ids: List<String>) {
        if (_state.value.healthBusy) return
        val app = getApplication<Application>()
        _state.update { it.copy(healthBusy = true) }
        viewModelScope.launch {
            try {
                val answer = client.fixVaultLinks(ids)
                val done = answer.optJSONObject("applied")?.optJSONArray("fixes")?.length() ?: 0
                val health = VaultHealthParse.from(answer.optJSONObject("health"))
                val said = app.resources.getQuantityString(R.plurals.notes_health_fixed, done, done)
                _state.update { it.copy(healthBusy = false, health = health ?: it.health, notice = Notice(said)) }
                // Notes changed, so the lists on this screen are read again.
                refresh()
            } catch (e: HqUnavailable) {
                _state.update { it.copy(healthBusy = false, notice = Notice(app.getString(R.string.notes_health_fix_failed))) }
            }
        }
    }

    /** Leaves everything that is here now alone, except what HQ can fix. Changes no note. */
    private fun setAsideHealth() {
        if (_state.value.healthBusy) return
        val app = getApplication<Application>()
        _state.update { it.copy(healthBusy = true) }
        viewModelScope.launch {
            try {
                val answer = client.setAsideVaultHealth()
                val health = VaultHealthParse.from(answer)
                val said = app.getString(R.string.notes_health_set_aside_done, answer.optInt("set_aside_now"))
                _state.update { it.copy(healthBusy = false, health = health ?: it.health, notice = Notice(said)) }
            } catch (e: HqUnavailable) {
                _state.update { it.copy(healthBusy = false, notice = Notice(app.getString(R.string.notes_health_leave_alone_failed))) }
            }
        }
    }

    /** Counts what was set aside or ignored again. */
    private fun countHealthAgain() {
        if (_state.value.healthBusy) return
        val app = getApplication<Application>()
        _state.update { it.copy(healthBusy = true) }
        viewModelScope.launch {
            try {
                val health = VaultHealthParse.from(client.countVaultHealthAgain())
                _state.update { it.copy(healthBusy = false, health = health ?: it.health, notice = Notice(app.getString(R.string.notes_health_counted_again))) }
            } catch (e: HqUnavailable) {
                _state.update { it.copy(healthBusy = false, notice = Notice(app.getString(R.string.notes_health_count_again_failed))) }
            }
        }
    }

    /** Takes back one repair run. A note edited since is left as the owner has it, and the line says so. */
    private fun undoHealth(runId: String) {
        if (_state.value.healthBusy) return
        val app = getApplication<Application>()
        _state.update { it.copy(healthBusy = true) }
        viewModelScope.launch {
            try {
                val answer = client.undoVaultRepair(runId)
                val undone = answer.optJSONObject("undone")
                val kept = undone?.optJSONArray("edited_since")?.length() ?: 0
                val back = (undone?.optJSONArray("restored")?.length() ?: 0) + (undone?.optJSONArray("untrashed")?.length() ?: 0)
                val said = if (kept > 0) app.resources.getQuantityString(R.plurals.notes_health_undo_kept, kept, kept) else app.resources.getQuantityString(R.plurals.notes_health_undone, back, back)
                val health = VaultHealthParse.from(answer.optJSONObject("health"))
                _state.update { it.copy(healthBusy = false, health = health ?: it.health, notice = Notice(said)) }
                refresh()
            } catch (e: HqUnavailable) {
                _state.update { it.copy(healthBusy = false, notice = Notice(app.getString(R.string.notes_health_undo_failed))) }
            }
        }
    }

    private fun openTrash() {
        push(NotesRoute.Trash)
        loadTrash()
    }

    private fun loadTrash() {
        _state.update { it.copy(trash = TrashView(loaded = false, failed = false)) }
        viewModelScope.launch {
            try {
                val (items, retentionDays) = client.trash()
                _state.update { s -> s.copy(trash = s.trash.copy(loaded = true, failed = false, items = items, retentionDays = retentionDays)) }
            } catch (e: HqUnavailable) {
                _state.update { s -> s.copy(trash = s.trash.copy(loaded = true, failed = true)) }
            }
        }
    }

    private fun toggleTrashed(trashPath: String) {
        if (trashPath in _state.value.trash.open) {
            _state.update { it.copy(trash = it.trash.copy(open = it.trash.open - trashPath)) }
            return
        }
        val app = getApplication<Application>()
        viewModelScope.launch {
            try {
                val text = client.trashedText(trashPath)
                _state.update { it.copy(trash = it.trash.copy(open = it.trash.open + (trashPath to text))) }
            } catch (e: HqUnavailable) {
                _state.update { it.copy(notice = Notice(app.getString(R.string.trash_read_failed))) }
            }
        }
    }

    private fun restoreTrashed(trashPath: String) {
        if (trashPath in _state.value.trash.busy) return
        _state.update { it.copy(trash = it.trash.copy(busy = it.trash.busy + trashPath)) }
        val app = getApplication<Application>()
        viewModelScope.launch {
            try {
                val restored = client.restoreNoteTo(trashPath)
                val place = VaultRules.restoredPlace(restored.to, restored.path)
                _state.update { s ->
                    s.copy(
                        notice = Notice(if (place == null) app.getString(R.string.trash_restored_vault) else app.getString(R.string.trash_restored_to, place)),
                        trash = s.trash.copy(
                            busy = s.trash.busy - trashPath,
                            items = s.trash.items.filter { it.trashPath != trashPath },
                            open = s.trash.open - trashPath,
                        ),
                    )
                }
                refresh()
            } catch (e: HqUnavailable) {
                _state.update { s ->
                    s.copy(
                        notice = Notice(app.getString(R.string.trash_restore_failed)),
                        trash = s.trash.copy(busy = s.trash.busy - trashPath),
                    )
                }
            }
        }
    }

    private fun newNote(folder: String) {
        _state.update { it.copy(write = NoteDrafts.blank(folder, drafts.find(null, folder))) }
        push(NotesRoute.Write(null))
    }

    /** Makes the note of the meeting on now and opens it ready to type under Notes, its reader underneath. */
    private fun startMeeting() {
        viewModelScope.launch {
            try {
                val path = client.newMeetingNote()
                val note = client.note(path)
                openNote(path)
                val body = NoteText.withoutFirstBlock(note.content)
                val editor = NoteDrafts.editor(path, NoteRefs.folderTrail(path), VaultRules.titleOf(note.content, path), body, note.hash, drafts.find(path)) { NoteText.caretUnder(it, "## Notes") }
                _state.update { it.copy(write = editor) }
                push(NotesRoute.Write(path))
            } catch (e: NoteNotFound) {
                _state.update { it.copy(notice = Notice(getApplication<Application>().getString(example.hq.spike.R.string.notes_new_meeting_fail))) }
            } catch (e: HqUnavailable) {
                _state.update { it.copy(notice = Notice(getApplication<Application>().getString(example.hq.spike.R.string.notes_new_meeting_fail))) }
            }
        }
    }

    private fun edit() {
        val ready = _state.value.reader as? ReaderPhase.Ready ?: return
        if (ready.note.truncated) {
            _state.update { it.copy(menu = false, notice = Notice(getApplication<Application>().getString(example.hq.spike.R.string.notes_too_long_edit))) }
            return
        }
        val body = NoteText.withoutFirstBlock(ready.note.body)
        val editor = NoteDrafts.editor(ready.note.path, NoteRefs.folderTrail(ready.note.path), ready.note.title, body, ready.note.hash, drafts.find(ready.note.path))
        _state.update { it.copy(write = editor) }
        push(NotesRoute.Write(ready.note.path))
    }

    private fun edit(change: (WriteState) -> WriteState) = _state.update { s -> s.write?.let { s.copy(write = change(it)) } ?: s }

    /** The same for an answer that took a while: it changes the editor it was asked from, never one opened since. */
    private fun edit(from: WriteState, change: (WriteState) -> WriteState) = edit { if (it.session == from.session) change(it) else it }

    /** Closes the editor [w] once HQ has its words, then runs [after]. An editor the owner already left stays left: no other page is closed for it. */
    private fun written(w: WriteState, after: () -> Unit) {
        val open = _state.value.write
        if (open == null || open.session == w.session) drafts.forget(w)
        if (open?.session != w.session) return
        _state.update { it.copy(write = null, stack = it.stack.dropLast(1)) }
        after()
    }

    private fun save() {
        val w = _state.value.write ?: return
        if (w.status == SaveStatus.Saving) return
        if (w.isNew && w.title.isBlank() && w.text.text.isBlank()) {
            _state.update { it.copy(notice = Notice(getApplication<Application>().getString(example.hq.spike.R.string.notes_write_first))) }
            return
        }
        edit { it.copy(status = SaveStatus.Saving, leaving = false) }
        viewModelScope.launch {
            try {
                val path = w.path ?: client.createNote(w.folder, w.title.ifBlank { firstLine(w.text.text) }, w.text.text, clientId = NoteSaveKey.of(w.session, w.folder, w.title, w.text.text))
                if (w.path != null) client.saveNote(path, w.text.text, w.base)
                written(w) { if (w.path == null) openNote(path) else reloadReader(path) }
            } catch (e: NoteChanged) {
                edit(w) { it.copy(status = SaveStatus.Unsaved, conflict = Conflict(e.by)) }
            } catch (e: HqUnavailable) {
                edit(w) { it.copy(status = SaveStatus.Failed) }
            }
        }
    }

    /** Shows what the note says now, beside the owner's own text, without losing either. */
    private fun seeTheirs() {
        val w = _state.value.write ?: return
        val path = w.path ?: return
        val c = w.conflict ?: return
        edit { it.copy(conflict = c.copy(busy = true)) }
        viewModelScope.launch {
            val theirs = try { NoteText.withoutFirstBlock(client.note(path).content) } catch (e: java.io.IOException) { null }
            edit(w) { it.copy(conflict = it.conflict?.copy(theirs = theirs, busy = false)) }
            // An unread note is not an empty one, and the button stays for another try.
            if (theirs == null) _state.update { it.copy(notice = Notice(getApplication<Application>().getString(R.string.notes_their_version_failed))) }
        }
    }

    /** Saves the owner's text as a new note beside the original, then shows the note as it is now. */
    private fun keepBoth() {
        val w = _state.value.write ?: return
        val path = w.path ?: return
        val c = w.conflict ?: return
        edit { it.copy(status = SaveStatus.Saving, conflict = c.copy(busy = true)) }
        viewModelScope.launch {
            try {
                val title = getApplication<Application>().getString(example.hq.spike.R.string.notes_your_version, w.title)
                val folder = path.substringBeforeLast('/')
                // The same id on a second try, so an answer lost on the way does not leave two copies.
                client.createNote(folder, title, w.text.text, clientId = NoteSaveKey.of(w.session, folder, title, w.text.text))
                written(w) { reloadReader(path) }
            } catch (e: HqUnavailable) {
                edit(w) { it.copy(status = SaveStatus.Failed, conflict = it.conflict?.copy(busy = false)) }
            }
        }
    }

    private fun sheetOf(body: example.hq.spike.data.NoteBody, pinned: Boolean) = NoteSheet(
        body.path, VaultRules.titleOf(body.content, body.path), NoteRefs.folderTrail(body.path), body.content, body.truncated, null, pinned, body.hash,
        body.writtenBy, body.review, body.why, body.tags, body.topics, body.turn,
    )

    private fun reloadReader(path: String) {
        val pinned = (_state.value.reader as? ReaderPhase.Ready)?.note?.pinned ?: false
        _state.update { it.copy(reader = ReaderPhase.Loading) }
        checkExplainSkill()
        viewModelScope.launch {
            val phase = try {
                val body = client.note(path)
                ReaderPhase.Ready(sheetOf(body, pinned), "edited just now")
            } catch (e: NoteNotFound) { ReaderPhase.Gone } catch (e: HqUnavailable) { ReaderPhase.Failed }
            _state.update { if (it.top == NotesRoute.Reader(path)) it.copy(reader = phase) else it }
        }
    }

    private fun leave() = back()

    private fun discard() {
        _state.value.write?.let(drafts::forget)
        popNow()
    }

    private fun firstLine(text: String) = text.lineSequence().firstOrNull { it.isNotBlank() }?.trim('#', ' ')?.take(TITLE_MAX).orEmpty()

    private fun checkExplainSkill() {
        if (frozen || _state.value.canExplain) return
        viewModelScope.launch {
            if (client.hasSkill(EXPLAINER_SKILL)) _state.update { it.copy(canExplain = true) }
        }
    }

    private companion object {
        const val SEARCH_WAIT_MS = 250L
        const val TITLE_MAX = 60
        const val SORT_KEY = "folder_sort"
        const val EXPLAINER_SKILL = "explainer-request"
    }
}
