package example.hq.spike.ui.tasks

import android.app.Application
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import example.hq.spike.data.AFTER_RETURN_MS
import example.hq.spike.data.HqClient.TaskComment
import example.hq.spike.data.HqClient
import example.hq.spike.data.HqClient.TaskItem
import example.hq.spike.R
import example.hq.spike.data.HqServices
import example.hq.spike.data.pollWhileShown
import example.hq.spike.ui.shell.Undo
import example.hq.spike.data.HqUnavailable
import java.time.LocalDate
import java.util.UUID
import kotlinx.coroutines.Job
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import org.json.JSONObject
import example.hq.spike.data.task
import example.hq.spike.data.taskTree
import example.hq.spike.data.initiativeBriefing
import example.hq.spike.data.liveWorkSessions
import example.hq.spike.data.tasks
import example.hq.spike.data.patchTask
import example.hq.spike.data.createTask
import example.hq.spike.data.taskCheckpoint
import example.hq.spike.data.taskComments
import example.hq.spike.data.addTaskComment
import example.hq.spike.data.archiveTask
import example.hq.spike.data.restoreTask

data class TaskLine(val text: String, val action: String? = null, val timeoutMs: Long? = null)

/** A task opened on its own page, with what hangs off it. [prompt] is "send back", "status" or "priority" while that step is open. */
data class TaskDetail(
    val task: TaskItem,
    val subtasks: List<TaskItem> = emptyList(),
    val comments: List<TaskComment> = emptyList(),
    val checkpoint: HqClient.TaskCheckpoint? = null,
    val prompt: String? = null,
    /** What was typed, per place it was typed in (the comment box, send back, a new sub-task), so opening one does not erase another. */
    val drafts: Map<String, String> = emptyMap(),
    val error: String? = null,
    val loading: Boolean = true,
    /** A write from this page is on its way; another tap waits for it. */
    val busy: Boolean = false,
    /** Goes with a new sub-task, so sending it again after a lost answer cannot add it twice. */
    val subKey: String = newKey(),
    /** HQ did not say what its sub-tasks are, so the page counts none. */
    val subsUnread: Boolean = false,
) {
    /** The rest of the page once HQ answered. A part it did not answer for (null) is said to be missing, never shown as empty. */
    fun read(subs: List<TaskItem>?, said: List<TaskComment>?, checkpoint: HqClient.TaskCheckpoint?, missing: String): TaskDetail = copy(
        subtasks = subs ?: subtasks, comments = said ?: comments, checkpoint = checkpoint, loading = false, subsUnread = subs == null,
        error = if (subs == null || said == null) missing else error,
    )

    /** Whether the sub-task count is known. */
    val subsKnown: Boolean get() = subtasks.isNotEmpty() || (!loading && !subsUnread)

    val draft: String get() = drafts[prompt ?: COMMENT_DRAFT] ?: ""

    /** The draft kept for [place] once [sent] has gone out, unless more was typed meanwhile. */
    fun withoutSent(place: String, sent: String): Map<String, String> = if (drafts[place]?.trim() == sent) drafts - place else drafts
}

private const val COMMENT_DRAFT = ""
private fun newKey() = "phone-" + UUID.randomUUID()

/** The quick-add sheet: one line, or the longer form after "Add details". */
data class QuickState(
    val text: String = "",
    val more: Boolean = false,
    val notes: String = "",
    val priority: String? = null,
    val due: LocalDate? = null,
    /** The repository the edge worker is to change; set, the task is queued for the worker. */
    val repo: String? = null,
    val saving: Boolean = false,
    val error: String? = null,
    /** Goes with the new task, so sending it again after a lost answer cannot add it twice. */
    val key: String = newKey(),
)

data class TasksUi(
    val loaded: Boolean = false,
    val offline: Boolean = false,
    val tab: TaskTab = TaskTab.Today,
    val tasks: List<TaskItem> = emptyList(),
    val expanded: Set<String> = emptySet(),
    val waitingOpen: Map<String, Boolean> = emptyMap(),
    val hidden: Set<String> = emptySet(),
    val detail: TaskDetail? = null,
    val quick: QuickState? = null,
    val line: TaskLine? = null,
    val today: LocalDate = LocalDate.now(),
    /** Which list the All tab shows, the archived tasks (read only when that list is chosen), and the helpers working now. */
    val chip: AllChip = AllChip.Active,
    val archived: List<TaskItem> = emptyList(),
    val sessions: List<HqClient.WorkSession> = emptyList(),
    /** The tasks picked on the All tab, what is being asked of them ("status" or "priority"), and a change in flight. */
    val selected: Set<String> = emptySet(),
    val bulkPrompt: String? = null,
    val bulking: Boolean = false,
    /** A bulk change waiting for the owner's yes, and whether the archived list has been read at least once. */
    val bulkAsk: Bulk? = null,
    val bulkReviewAsk: WaitingGroup? = null,
    val archivedLoaded: Boolean = false,
    /** What the All tab is narrowed to, the tree it is chosen from (read when the sheet first opens), and whether that sheet is open. */
    val scope: TaskScope = TaskScope.Everything,
    val tree: TaskTree? = null,
    val treeFailed: Boolean = false,
    val filterOpen: Boolean = false,
    /** The briefing page for an initiative, while it is open. */
    val briefing: BriefingUi? = null,
    /** While you were away: what HQ's checks did in the last 24 hours, on this phone and on a server HQ. */
    val away: AwayUi = AwayUi(),
    /** The words of this screen; the view model and the screen both set it, and no list shows without it. */
    val words: example.hq.spike.ui.shell.Words? = null,
) {
    /** HQ did not answer and no list was ever read, so a blank screen would read as "no tasks". */
    val unanswered: Boolean get() = loaded && offline && tasks.isEmpty()

    /** Whether a task is inside what the All tab is narrowed to. */
    val keep: (TaskItem) -> Boolean get() = TaskFilters.keeps(tree, scope)
    /** The tasks the All tab counts and lists from, narrowed by the filter. */
    val scoped: List<TaskItem> get() = tasks.filter(keep)

    /** The tasks the All tab shows now: only these can be picked or changed. */
    val visibleIds: Set<String> get() = groups.flatMapTo(HashSet()) { g -> g.tasks.map { it.id } }
    val workingIds: Set<String> get() = sessions.mapTo(HashSet()) { it.taskId }
    val shown: List<TaskItem> get() = tasks.filter { it.id !in hidden }
    /** Sorted and grouped once for each state, however often the screen asks. */
    val groups: List<TaskGroup> by lazy(LazyThreadSafetyMode.NONE) { words?.let { w ->
        when (tab) {
            TaskTab.Today -> TasksLogic.today(w, shown, today)
            TaskTab.Upcoming -> TasksLogic.upcoming(w, shown, today)
            TaskTab.All -> TasksLogic.allList(w, shown.filter(keep), chip, archived.filter(keep))
        }
    } ?: emptyList() }

    /** Initiative sub-groups for the Waiting on you section on the Today tab. */
    val waitingGroups: List<WaitingGroup> by lazy(LazyThreadSafetyMode.NONE) { words?.let { w ->
        groups.firstOrNull { it.key == "waiting" }?.let { WaitingGroups.group(w, it.tasks, tree) }
    } ?: emptyList() }
}

/** The briefing read from this phone's HQ and a server HQ, each with when the phone last read it. A server part read from the saved copy is [serverStale]. */
data class AwayUi(
    val phone: Away? = null,
    val phoneAtMs: Long? = null,
    val server: Away? = null,
    val serverHost: String? = null,
    val serverAtMs: Long? = null,
    val serverStale: Boolean = false,
    val open: Boolean = false,
    /** The failure line shown when this phone's HQ could not be read and nothing was read before; null otherwise. */
    @androidx.annotation.StringRes val phoneFailure: Int? = null,
) {
    val hasNews: Boolean get() = phone?.hasNews == true || server?.hasNews == true
}

class TasksActions(
    val onTab: (TaskTab) -> Unit = {},
    val onRefresh: () -> Unit = {},
    val onToggleGroup: (String) -> Unit = {},
    val onToggleWaitingGroup: (String) -> Unit = {},
    val onDone: (TaskItem) -> Unit = {},
    val onTomorrow: (TaskItem) -> Unit = {},
    val onUndo: () -> Unit = {},
    val onDismissLine: () -> Unit = {},
    val onOpen: (TaskItem) -> Unit = {},
    val onClose: () -> Unit = {},
    val onMarkDone: () -> Unit = {},
    val onPrompt: (String?) -> Unit = {},
    val onDraft: (String) -> Unit = {},
    val onSendBack: () -> Unit = {},
    val onStatus: (String) -> Unit = {},
    val onPriority: (String?) -> Unit = {},
    val onToggleSub: (TaskItem) -> Unit = {},
    val onAddSub: () -> Unit = {},
    val onComment: () -> Unit = {},
    val onArchive: () -> Unit = {},
    val onQuick: (QuickState?) -> Unit = {},
    val onQuickSave: () -> Unit = {},
    val onChip: (AllChip) -> Unit = {},
    val onFilter: (Boolean) -> Unit = {},
    val onScope: (TaskScope) -> Unit = {},
    val onBriefing: (Boolean) -> Unit = {},
    val onRestore: () -> Unit = {},
    val onSelect: (String) -> Unit = {},
    val onSelectAll: (List<String>) -> Unit = {},
    val onClearSelection: () -> Unit = {},
    val onBulkPrompt: (String?) -> Unit = {},
    val onBulk: (Bulk) -> Unit = {},
    val onBulkAsk: (Bulk?) -> Unit = {},
    val onBulkReviewAsk: (WaitingGroup?) -> Unit = {},
    val onBulkReviewConfirm: (WaitingGroup) -> Unit = {},
    val onAway: (Boolean) -> Unit = {},
    val onAwayInitiative: (String) -> Unit = {},
    val onAwayToday: () -> Unit = {},
)

class TasksViewModel(app: Application) : AndroidViewModel(app) {
    private val client = HqServices.get(app).client
    private val _state = MutableStateFlow(TasksUi(words = example.hq.spike.ui.shell.Words.of(app)))
    val state: StateFlow<TasksUi> = _state
    private var frozen = false
    private var undo: (suspend () -> Unit)? = null
    private var lineJob: Job? = null
    private var refreshSeq = 0
    private var treeFailedAtMs: Long? = null
    private var treeJob: Job? = null
    private val writing = mutableSetOf<String>()
    private val restoring = mutableSetOf<String>()

    val actions = TasksActions(
        onTab = ::chooseTab, onRefresh = { viewModelScope.launch { refresh() } },
        onToggleGroup = { k -> _state.update { it.copy(expanded = if (k in it.expanded) it.expanded - k else it.expanded + k) } },
        onToggleWaitingGroup = { k -> _state.update { it.copy(waitingOpen = WaitingGroups.toggleOpen(it.waitingOpen, k, it.waitingGroups)) } },
        onDone = ::done, onTomorrow = ::tomorrow, onUndo = ::undoLast, onDismissLine = { _state.update { it.copy(line = null) }; undo = null },
        onOpen = ::open, onClose = ::closeDetail, onMarkDone = { _state.value.detail?.task?.let(::done); _state.update { it.copy(detail = null) } },
        onPrompt = { p -> detail { it.copy(prompt = p) } },
        onDraft = { d -> detail { it.copy(drafts = it.drafts + ((it.prompt ?: COMMENT_DRAFT) to d)) } }, onSendBack = ::sendBack,
        onStatus = { s -> patchDetail(JSONObject().put("status", s)) }, onPriority = { p -> patchDetail(JSONObject().put("priority", p ?: JSONObject.NULL)) },
        onToggleSub = ::toggleSub, onAddSub = ::addSub, onComment = ::comment, onArchive = ::archive,
        onQuick = ::quick, onQuickSave = ::saveQuick,
        onChip = ::chooseChip, onRestore = ::restore, onFilter = ::openFilter, onScope = ::chooseScope, onBriefing = ::openBriefing,
        onSelect = { id -> _state.update { if (it.bulking) it else it.copy(selected = if (id in it.selected) it.selected - id else it.selected + id) } },
        onSelectAll = { ids -> _state.update { if (it.bulking) it else it.copy(selected = ids.toSet()) } },
        onClearSelection = { _state.update { if (it.bulking) it else it.copy(selected = emptySet(), bulkPrompt = null) } },
        onBulkPrompt = { p -> _state.update { it.copy(bulkPrompt = p) } }, onBulk = ::askBulk, onBulkAsk = { c -> if (c == null) _state.update { it.copy(bulkAsk = null) } else runBulk(c) },
        onBulkReviewAsk = { g -> _state.update { if (it.bulking) it else it.copy(bulkReviewAsk = g) } },
        onBulkReviewConfirm = ::runBulkReview,
        onAway = ::openAway,
        onAwayInitiative = { id -> _state.update { it.copy(tab = TaskTab.All, chip = AllChip.Done, scope = TaskScope.Initiative(id), selected = emptySet(), away = it.away.copy(open = false)) } },
        onAwayToday = { _state.update { it.copy(tab = TaskTab.Today, away = it.away.copy(open = false)) } },
    )

    private val saved = example.hq.spike.data.SavedCopy.of(app)
    private var awayReadAt = 0L

    /** Words typed on a task's page and not sent, so Back (or a link that moves on) does not throw them away. */
    private val keptDrafts = KeptDrafts()
    private val quickPark = QuickPark()

    init {
        loadSavedAway()
        viewModelScope.launch {
            pollWhileShown(POLL_MS, onReturnAfterMs = AFTER_RETURN_MS) {
                if (!frozen) refresh()
                if (!frozen && _state.value.tab == TaskTab.Today) readAway()
            }
        }
        // Every time HQ turns Connected the briefing is read again, whatever the clock says.
        viewModelScope.launch {
            var was = false
            HqServices.get(app).status.collect { st ->
                val live = st == example.hq.spike.data.Connection.Connected
                if (live && !was && !frozen) readAway(force = true)
                was = live
            }
        }
    }

    private fun openAway(open: Boolean) {
        _state.update { it.copy(away = it.away.copy(open = open)) }
        if (open) viewModelScope.launch { readAway() }
    }

    /** What was saved on the phone is shown at once, so the card is there before HQ answers and when it cannot. */
    private fun loadSavedAway() {
        val phone = saved.read(AWAY_PHONE)
        val server = saved.read(AWAY_SERVER)
        if (phone == null && server == null) return
        _state.update {
            it.copy(away = it.away.copy(
                phone = phone?.let { s -> Away.parse(s.body) }, phoneAtMs = phone?.atMs,
                server = server?.let { s -> Away.parse(s.body) }, serverAtMs = server?.atMs, serverHost = server?.body?.optString("host")?.takeIf { h -> h.isNotEmpty() }, serverStale = server != null,
            ))
        }
    }

    /** Reads the briefing from this phone's HQ and from a server HQ, at most every two minutes unless [force]. A failed read keeps the saved copy. */
    private suspend fun readAway(force: Boolean = false) {
        val now = System.currentTimeMillis()
        if (!force && now - awayReadAt < AWAY_EVERY_MS) return
        awayReadAt = now
        val app = getApplication<Application>()
        try {
            val body = client.verificationBriefing(AWAY_HOURS)
            if (body == null) {
                saved.forget(AWAY_PHONE)
                _state.update { it.copy(away = it.away.copy(phone = null, phoneAtMs = null, phoneFailure = null)) }
            } else {
                saved.write(AWAY_PHONE, example.hq.spike.data.SavedCopy.Source.Phone, body, now)
                _state.update { it.copy(away = it.away.copy(phone = Away.parse(body), phoneAtMs = now, phoneFailure = null)) }
            }
        } catch (e: HqUnavailable) {
            // What is on screen is what was last read, with its time; with nothing read yet the page says why.
            val failure = AwayWords.loadFailure(HqServices.get(app).status.value)
            _state.update { it.copy(away = it.away.copy(phoneFailure = failure)) }
        }
        val server = withContext(kotlinx.coroutines.Dispatchers.IO) { example.hq.spike.ServerHq.current(app) }
        if (server == null) {
            _state.update { it.copy(away = it.away.copy(server = null, serverAtMs = null, serverHost = null, serverStale = false)) }
            return
        }
        val host = java.net.URI(server.address).host
        val reply = try {
            withContext(kotlinx.coroutines.Dispatchers.IO) { example.hq.spike.ServerHq.call(server.address, "/api/verification/briefing?hours=$AWAY_HOURS", server.token, null, null) }
        } catch (e: java.io.IOException) { null }
        when {
            reply != null && reply.status == HTTP_OK -> {
                val body = JSONObject(reply.body).put("host", host)
                saved.write(AWAY_SERVER, example.hq.spike.data.SavedCopy.Source.Server, body, now)
                _state.update { it.copy(away = it.away.copy(server = Away.parse(body), serverAtMs = now, serverHost = host, serverStale = false)) }
            }
            reply != null && reply.status == HTTP_NOT_FOUND -> {
                saved.forget(AWAY_SERVER)
                _state.update { it.copy(away = it.away.copy(server = null, serverAtMs = null, serverHost = null, serverStale = false)) }
            }
            reply != null && reply.status == HTTP_UNAUTHORIZED -> {
                example.hq.spike.ServerHq.markSignedOut(app)
                _state.update { it.copy(away = it.away.copy(server = null, serverAtMs = null, serverHost = null, serverStale = false)) }
            }
            else -> _state.update { it.copy(away = it.away.copy(serverStale = it.away.server != null || it.away.serverAtMs != null)) }
        }
    }

    fun freeze(fixed: TasksUi) {
        frozen = true
        _state.value = fixed
    }

    /** A refresh that began before a write finished is dropped, so it cannot bring a finished task back. */
    suspend fun refresh() {
        val seq = ++refreshSeq
        // The extras are only read for the list that shows them, and a failed read keeps what was there. All are asked together.
        val onAll = _state.value.tab == TaskTab.All
        val wantArchived = onAll && _state.value.chip == AllChip.Archived
        var tasks: List<HqClient.TaskItem>? = null
        var sessions: List<HqClient.WorkSession>? = null
        var archived: List<HqClient.TaskItem>? = null
        coroutineScope {
            val liveRead = if (onAll) async { try { client.liveWorkSessions() } catch (e: HqUnavailable) { null } } else null
            val archivedRead = if (wantArchived) async { try { client.tasks(archived = true) } catch (e: HqUnavailable) { null } } else null
            tasks = try { client.tasks() } catch (e: HqUnavailable) { null }
            sessions = liveRead?.await()
            archived = archivedRead?.await()
        }
        // Without the list itself the extras say nothing.
        if (tasks == null) { sessions = null; archived = null }
        if (frozen || seq != refreshSeq) return
        val read = tasks
        _state.update { s ->
            if (read == null) s.copy(loaded = true, offline = true)
            else s.copy(
                loaded = true, offline = false, tasks = read, sessions = sessions ?: s.sessions, archived = archived ?: s.archived, archivedLoaded = s.archivedLoaded || archived != null,
                hidden = s.hidden.filter { it in writing }.toSet(), today = LocalDate.now(),
                detail = s.detail?.let { d -> read.firstOrNull { it.id == d.task.id }?.let { fresh -> d.copy(task = fresh) } ?: d },
            ).let { next ->
                next.copy(
                    selected = next.selected intersect next.visibleIds,
                    waitingOpen = WaitingGroups.recordDefaults(next.waitingOpen, next.waitingGroups),
                )
            }
        }
        maybeRefreshTree()
    }

    /** Loads the initiative tree off the critical path when Today shows Waiting tasks and cooldown allows. */
    private fun maybeRefreshTree() {
        val s = _state.value
        if (s.tab != TaskTab.Today) return
        val waitingTasks = s.groups.firstOrNull { it.key == "waiting" }?.tasks.orEmpty()
        if (waitingTasks.isEmpty()) return
        val unknown = WaitingGroups.hasUnknownInitiative(waitingTasks, s.tree)
        if (!WaitingGroups.shouldReadTree(s.tree, treeFailedAtMs, System.currentTimeMillis(), unknown)) return
        if (treeJob?.isActive == true) return
        treeJob = viewModelScope.launch {
            try {
                val fetched = client.taskTree()
                treeFailedAtMs = null
                _state.update { it.copy(tree = fetched, treeFailed = false) }
            } catch (e: HqUnavailable) {
                treeFailedAtMs = System.currentTimeMillis()
                _state.update { it.copy(treeFailed = true) }
            }
        }
    }

    /** Applies one change to every selected task, four at a time, and says what happened to each. Tasks that failed stay selected. */
    /** Finishing many tasks at once asks first; every other change goes straight through. */
    private fun askBulk(change: Bulk) {
        val n = pickedTasks().size
        if (change == Bulk.Status("complete") && n > 1) _state.update { it.copy(bulkPrompt = null, bulkAsk = change) } else runBulk(change)
    }

    /** The selected tasks that are still on the list: one that moved off it meanwhile is not changed by a tap on rows that no longer show it. */
    private fun pickedTasks(): List<TaskItem> {
        val visible = _state.value.visibleIds
        return _state.value.tasks.filter { it.id in _state.value.selected && it.id in visible }
    }

    private fun runBulk(change: Bulk) {
        val picked = pickedTasks()
        if (picked.isEmpty() || _state.value.bulking) return
        _state.update { it.copy(bulkPrompt = null, bulkAsk = null, bulking = true) }
        viewModelScope.launch {
            val gate = Semaphore(BulkEdit.IN_FLIGHT)
            val results = coroutineScope { picked.map { t -> async { gate.withPermit { applyOne(change, t) } } }.awaitAll() }
            val failedIds = picked.zip(results).filter { it.second is Applied.Failed }.mapTo(HashSet()) { it.first.id }
            refreshSeq++
            _state.update { it.copy(bulking = false, selected = failedIds) }
            val moved = picked.zip(results).filter { it.second is Applied.Changed }.map { it.first }
            if (change == Bulk.Status("complete") && moved.isNotEmpty() && failedIds.isEmpty()) {
                val line = getApplication<Application>().getString(R.string.bulk_done_line, moved.size.toString())
                say(line, getApplication<Application>().getString(R.string.undo)) {
                    moved.forEach { t -> BulkEdit.patchFor(Bulk.Status(t.status), t.copy(status = "complete"))?.let { client.patchTask(t.id, it) } }
                    refresh()
                }
            } else say(BulkEdit.summary(example.hq.spike.ui.shell.Words.of(getApplication()), change, results))
            refresh()
        }
    }

    /** Moves old ready_for_review tasks in [group] to complete and offers an 8-second Undo for the ones that actually changed. */
    private fun runBulkReview(group: WaitingGroup) {
        if (_state.value.bulking) return
        val currentEligible = WaitingGroups.eligibleForGroup(_state.value.tasks, group.initiativeId)
        if (currentEligible.isEmpty()) {
            _state.update { it.copy(bulkReviewAsk = null) }
            return
        }
        _state.update { it.copy(bulkReviewAsk = null, bulking = true) }
        viewModelScope.launch {
            val outcome = WaitingBulkReview.markReviewed(currentEligible) { id, body -> client.patchTask(id, body) }
            refreshSeq++
            _state.update { it.copy(bulking = false) }
            val line = WaitingBulkReview.summaryLine(w(), outcome)
            if (outcome.moved.isNotEmpty()) {
                say(line, w().s(R.string.undo), timeoutMs = WaitingGroups.UNDO_REVIEWED_MS) {
                    val undoOutcome = WaitingBulkReview.undoReviewed(outcome.moved) { id, body -> client.patchTask(id, body) }
                    if (undoOutcome.failedCount > 0) say(w().s(R.string.tasks_undo_partial_fail, undoOutcome.failedCount.toString()))
                    refresh()
                }
            } else {
                say(line)
            }
            refresh()
        }
    }

    private suspend fun applyOne(change: Bulk, t: TaskItem): Applied {
        val body = BulkEdit.patchFor(change, t) ?: return Applied.Already
        return try {
            client.patchTask(t.id, body)
            Applied.Changed
        } catch (e: HqUnavailable) {
            Applied.Failed(t.displayId.ifBlank { t.title }, BulkEdit.failure(e.status))
        }
    }

    private fun chooseTab(tab: TaskTab) {
        _state.update { if (it.bulking) it else it.copy(tab = tab, selected = emptySet(), bulkPrompt = null, bulkAsk = null) }
        // Coming to All reads the helpers working now, which are not read while another tab shows.
        if (tab == TaskTab.All) viewModelScope.launch { refresh() }
        if (tab == TaskTab.Today) viewModelScope.launch { readAway() }
    }

    /** The sheet opens at once with the last tree it read; the tree is read again each time, since a space or an initiative can appear with any new task. */
    private fun openFilter(open: Boolean) {
        _state.update { it.copy(filterOpen = open) }
        if (!open) return
        viewModelScope.launch {
            try {
                val tree = client.taskTree()
                _state.update { it.copy(tree = tree, treeFailed = false) }
            } catch (e: HqUnavailable) {
                _state.update { it.copy(treeFailed = true) }
            }
        }
    }

    /** The briefing of the initiative the list is narrowed to; false closes it. */
    private fun openBriefing(open: Boolean) {
        val state = _state.value
        val scope = state.scope as? TaskScope.Initiative
        if (!open || scope == null) { _state.update { it.copy(briefing = null) }; return }
        val name = TaskFilters.label(state.tree, scope) ?: scope.id
        _state.update { it.copy(briefing = BriefingUi(scope.id, name), filterOpen = false) }
        viewModelScope.launch {
            val phase = try { BriefingPhase.Ready(client.initiativeBriefing(scope.id)) } catch (e: HqUnavailable) { BriefingPhase.Failed(missing = e.status == HTTP_NOT_FOUND) }
            _state.update { s -> if (s.briefing?.initiativeId == scope.id) s.copy(briefing = s.briefing.copy(phase = phase)) else s }
        }
    }

    private fun chooseScope(scope: TaskScope) {
        _state.update { if (it.bulking) it else it.copy(scope = scope, filterOpen = false, selected = emptySet(), bulkPrompt = null, bulkAsk = null) }
    }

    private fun chooseChip(chip: AllChip) {
        _state.update { if (it.bulking) it else it.copy(chip = chip, selected = emptySet(), bulkPrompt = null, bulkAsk = null) }
        if (chip == AllChip.Archived) viewModelScope.launch { refresh() }
    }

    /** Brings an archived task back, with the sub-tasks archived along with it. */
    private fun restore() {
        val t = _state.value.detail?.task ?: return
        if (!restoring.add(t.id)) return
        viewModelScope.launch {
            try {
                client.restoreTask(t.id)
                _state.update { it.copy(detail = null, archived = it.archived.filter { a -> a.id != t.id }) }
                say(w().s(R.string.tasks_task_restored))
                refresh()
            } catch (e: HqUnavailable) {
                say(why(e, R.string.tasks_restore_no_reply))
            } finally {
                restoring.remove(t.id)
            }
        }
    }

    private fun detail(change: (TaskDetail) -> TaskDetail) = _state.update { s -> s.detail?.let { s.copy(detail = change(it)) } ?: s }

    /** Changes the open page only if it is still the page of task [id]; an answer for a task left behind is ignored. */
    private fun detailOf(id: String, change: (TaskDetail) -> TaskDetail) = _state.update { s -> if (s.detail?.task?.id == id) s.copy(detail = change(s.detail)) else s }

    private fun begin(id: String) {
        writing += id
        _state.update { it.copy(hidden = it.hidden + id) }
    }

    private fun succeeded(id: String) {
        writing -= id
        refreshSeq++
    }

    private fun failed(id: String) {
        writing -= id
        _state.update { it.copy(hidden = it.hidden - id) }
    }

    private fun w() = example.hq.spike.ui.shell.Words.of(getApplication<Application>())

    private fun why(e: HqUnavailable, notAnswering: Int) = w().s(when (e.status) {
        HTTP_CONFLICT -> R.string.tasks_changed_meanwhile
        HTTP_BAD_REQUEST -> R.string.tasks_not_accepted
        HTTP_NOT_FOUND -> R.string.tasks_task_gone
        else -> notAnswering
    })

    private fun say(text: String, action: String? = null, timeoutMs: Long? = null, undoWith: (suspend () -> Unit)? = null) {
        undo = undoWith
        _state.update { it.copy(line = TaskLine(text, action, timeoutMs)) }
    }

    /** Finishes a task at once and offers Undo; a 409 says it changed meanwhile and reloads. */
    private fun done(t: TaskItem) {
        begin(t.id)
        viewModelScope.launch {
            try {
                client.patchTask(t.id, JSONObject().put("status", "complete").put("expected_status", t.status))
                succeeded(t.id)
                say(w().s(R.string.tasks_done_line, t.title.take(TITLE_IN_LINE)), w().s(R.string.undo)) {
                    val back = JSONObject().put("status", t.status).put("expected_status", "complete")
                    // Leaving "blocked" clears the reason, so it goes back with the status.
                    if (t.status == "blocked") t.blockedReason?.let { back.put("blocked_reason", it) }
                    client.patchTask(t.id, back)
                    refresh()
                }
            } catch (e: HqUnavailable) {
                failed(t.id)
                say(why(e, R.string.tasks_finish_no_reply))
                refresh()
            }
        }
    }

    /** Moves a task to tomorrow by setting its start date; refused when it is due before then. */
    private fun tomorrow(t: TaskItem) {
        val date = LocalDate.now().plusDays(1)
        begin(t.id)
        viewModelScope.launch {
            try {
                client.patchTask(t.id, JSONObject().put("start_date", date.toString()))
                succeeded(t.id)
                say(w().s(R.string.tasks_moved_tomorrow), w().s(R.string.undo)) {
                    client.patchTask(t.id, JSONObject().put("start_date", t.startDate ?: JSONObject.NULL))
                    refresh()
                }
                refresh()
            } catch (e: HqUnavailable) {
                failed(t.id)
                say(if (e.status == HTTP_BAD_REQUEST) w().s(R.string.tasks_due_before_tomorrow) else why(e, R.string.tasks_move_no_reply))
            }
        }
    }

    private fun undoLast() {
        val action = undo ?: return
        undo = null
        lineJob?.cancel()
        _state.update { it.copy(line = null) }
        viewModelScope.launch { try { action() } catch (e: HqUnavailable) { say(w().s(R.string.tasks_undo_no_reply)) } }
    }

    /**
     * Opens the task with this short id over whatever is showing, so Back returns there. If the list does not have it
     * (not loaded yet, a sub-task, offline) it is looked for once more, and [onMissing] is called if it is still not there.
     */
    fun openRef(ref: String, onMissing: () -> Unit) {
        viewModelScope.launch {
            val task = _state.value.tasks.firstOrNull { it.displayId == ref } ?: run { refresh(); _state.value.tasks.firstOrNull { it.displayId == ref } }
            if (task != null) open(task) else { say(w().s(R.string.tasks_not_found_ref, ref)); onMissing() }
        }
    }

    /** Opens the task with this id, as [openRef] does for a short id. */
    fun openById(id: String, onMissing: () -> Unit) {
        viewModelScope.launch {
            val task = _state.value.tasks.firstOrNull { it.id == id }
                ?: run { refresh(); _state.value.tasks.firstOrNull { it.id == id } }
                // The list leaves out sub-tasks and shelved tasks, which the Graph and a link may still name.
                ?: try { client.task(id) } catch (e: HqUnavailable) { null }
            if (task != null) open(task) else { say(w().s(R.string.tasks_not_found)); onMissing() }
        }
    }

    private fun closeDetail() {
        _state.value.detail?.let { keptDrafts.keep(it.task.id, it.drafts) }
        _state.update { it.copy(detail = null) }
    }

    private fun open(t: TaskItem) {
        _state.update { it.copy(detail = TaskDetail(t, drafts = keptDrafts.of(t.id))) }
        if (t.archivedAt != null) { detailOf(t.id) { it.copy(loading = false) }; return }
        viewModelScope.launch {
            val subs = try { client.tasks(parentId = t.id) } catch (e: HqUnavailable) { null }
            val comments = try { client.taskComments(t.id) } catch (e: HqUnavailable) { null }
            val checkpoint = try { client.taskCheckpoint(t.id) } catch (e: HqUnavailable) { null }
            detailOf(t.id) { it.read(subs, comments, checkpoint, w().s(R.string.tasks_detail_no_reply)) }
        }
    }

    private fun patchDetail(change: JSONObject) {
        val d = _state.value.detail ?: return
        if (d.busy) return
        val id = d.task.id
        detailOf(id) { it.copy(prompt = null, busy = true, error = null) }
        viewModelScope.launch {
            try {
                val updated = client.patchTask(id, change.put("expected_status", d.task.status))
                detailOf(id) { it.copy(task = updated, busy = false) }
                refresh()
            } catch (e: HqUnavailable) {
                detailOf(id) { it.copy(busy = false, error = why(e, R.string.tasks_save_no_reply)) }
                if (e.status == HTTP_CONFLICT) refresh()
            }
        }
    }

    /** "Send back": the answer to "What should change?" goes in as a comment, then the task returns to In progress. */
    private fun sendBack() {
        val d = _state.value.detail ?: return
        if (d.draft.isBlank() || d.busy) return
        val id = d.task.id
        val sent = d.draft.trim()
        detailOf(id) { it.copy(busy = true, error = null) }
        viewModelScope.launch {
            try {
                client.addTaskComment(id, sent)
            } catch (e: HqUnavailable) {
                detailOf(id) { it.copy(busy = false, error = w().s(R.string.tasks_send_back_no_reply)) }
                return@launch
            }
            // The note is in, so it is not typed again if the move below fails.
            detailOf(id) { it.copy(drafts = it.withoutSent("sendback", sent)) }
            try {
                client.patchTask(id, JSONObject().put("status", "in_progress").put("expected_status", "ready_for_review"))
                closeIfOpen(id)
                say(w().s(R.string.tasks_sent_back))
            } catch (e: HqUnavailable) {
                if (e.status == HTTP_CONFLICT) {
                    closeIfOpen(id)
                    say(w().s(R.string.tasks_changed_note_added))
                } else {
                    detailOf(id) { it.copy(busy = false, prompt = null, error = w().s(R.string.tasks_note_added_not_moved)) }
                }
            }
            refresh()
        }
    }

    private fun closeIfOpen(id: String) = _state.update { s -> if (s.detail?.task?.id == id) s.copy(detail = null) else s }

    private fun toggleSub(s: TaskItem) {
        val parent = _state.value.detail?.task?.id ?: return
        val to = if (s.status == "complete") "to_do" else "complete"
        detailOf(parent) { d -> d.copy(subtasks = d.subtasks.map { if (it.id == s.id) it.copy(status = to) else it }) }
        viewModelScope.launch {
            try {
                client.patchTask(s.id, JSONObject().put("status", to).put("expected_status", s.status))
                refresh()
            } catch (e: HqUnavailable) {
                val subs = try { client.tasks(parentId = parent) } catch (e2: HqUnavailable) { null }
                detailOf(parent) { d -> d.copy(subtasks = subs ?: d.subtasks, error = why(e, R.string.tasks_save_no_reply)) }
            }
        }
    }

    private fun addSub() {
        val d = _state.value.detail ?: return
        if (d.draft.isBlank() || d.prompt != "sub" || d.busy) return
        val id = d.task.id
        val sent = d.draft.trim()
        detailOf(id) { it.copy(busy = true, error = null) }
        viewModelScope.launch {
            try {
                // The key follows the words, so sending the same ones again after a lost answer adds nothing twice, and different ones are new.
                client.createTask(JSONObject().put("title", sent).put("parent_task_id", id).put("created_by", "operator").put("external_id", "${d.subKey}-${sent.hashCode()}"))
            } catch (e: HqUnavailable) {
                detailOf(id) { it.copy(busy = false, error = why(e, R.string.tasks_add_sub_no_reply)) }
                return@launch
            }
            val subs = try { client.tasks(parentId = id) } catch (e: HqUnavailable) { null }
            detailOf(id) { it.copy(prompt = null, drafts = it.withoutSent("sub", sent), subtasks = subs ?: it.subtasks, busy = false, subKey = newKey()) }
            refresh()
        }
    }

    private fun comment() {
        val d = _state.value.detail ?: return
        if (d.draft.isBlank() || d.prompt != null || d.busy) return
        val id = d.task.id
        val sent = d.draft.trim()
        detailOf(id) { it.copy(busy = true, error = null) }
        viewModelScope.launch {
            try {
                client.addTaskComment(id, sent)
            } catch (e: HqUnavailable) {
                detailOf(id) { it.copy(busy = false, error = why(e, R.string.tasks_comment_no_reply)) }
                return@launch
            }
            val comments = try { client.taskComments(id) } catch (e: HqUnavailable) { null }
            detailOf(id) { it.copy(drafts = it.withoutSent(COMMENT_DRAFT, sent), comments = comments ?: it.comments, busy = false) }
        }
    }

    private fun archive() {
        val t = _state.value.detail?.task ?: return
        _state.update { it.copy(detail = null) }
        begin(t.id)
        viewModelScope.launch {
            try {
                client.archiveTask(t.id)
                succeeded(t.id)
                say(w().s(R.string.undo_task_archived), w().s(R.string.undo)) { client.restoreTask(t.id); refresh() }
            } catch (e: HqUnavailable) {
                failed(t.id)
                say(if (e.status == HTTP_BAD_REQUEST && t.subtaskCount > 0) w().s(R.string.tasks_delete_subs_first) else why(e, R.string.tasks_delete_no_reply))
            }
        }
    }

    private fun quick(q: QuickState?) {
        val now = _state.value.quick
        val opening = now == null && q != null
        // Dismissed with words in it: kept for the next New task. Adding the task clears the sheet by another road and keeps nothing.
        if (q == null) quickPark.closing(now)
        val shown = if (opening && q != null) quickPark.opening(q) else q
        _state.update { it.copy(quick = shown) }
    }

    private fun saveQuick() {
        val q = _state.value.quick ?: return
        val parsed = QuickAdd.parse(w(), q.text, LocalDate.now())
        if (parsed.title.isBlank() || q.saving) return
        _state.update { it.copy(quick = q.copy(saving = true, error = null)) }
        viewModelScope.launch {
            try {
                val body = JSONObject().put("title", parsed.title).put("created_by", "operator").put("external_id", "${q.key}-${listOf(q.text, q.notes, q.priority, q.due).hashCode()}")
                (q.priority ?: parsed.priority)?.let { body.put("priority", it) }
                parsed.startDate?.let { body.put("start_date", it.toString()) }
                q.due?.let { body.put("due_date", it.toString()) }
                val description = q.notes.trim()
                if (description.isNotBlank()) body.put("description", description)
                parsed.initiative?.let { body.put("initiative", it.replaceFirstChar { c -> c.uppercase() }) }
                client.createTask(body)
                _state.update { it.copy(quick = null) }
                say(w().s(R.string.tasks_task_added))
                refresh()
            } catch (e: HqUnavailable) {
                _state.update { it.copy(quick = it.quick?.copy(saving = false, error = why(e, R.string.tasks_add_sub_no_reply))) }
            }
        }
    }

    private companion object {
        const val POLL_MS = 30_000L
        const val AWAY_EVERY_MS = 120_000L
        const val AWAY_HOURS = 24
        const val AWAY_PHONE = "away_phone"
        const val AWAY_SERVER = "away_server"
        const val HTTP_OK = 200
        const val HTTP_UNAUTHORIZED = 401
        const val LINE_MS = 5_000L
        const val TITLE_IN_LINE = 40
        const val HTTP_BAD_REQUEST = 400
        const val HTTP_NOT_FOUND = 404
        const val HTTP_CONFLICT = 409
    }
}
