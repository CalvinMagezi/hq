package example.hq.spike.ui.helpers

import android.app.Application
import androidx.lifecycle.AndroidViewModel
import example.hq.spike.R
import example.hq.spike.data.AFTER_RETURN_MS
import example.hq.spike.ui.tasks.KeptDrafts
import example.hq.spike.ui.shell.Words
import androidx.lifecycle.viewModelScope
import example.hq.spike.data.HqClient
import example.hq.spike.data.HqClient.HelperHost
import example.hq.spike.data.HqClient.HelperRow
import example.hq.spike.data.HqServices
import example.hq.spike.data.pollWhileShown
import example.hq.spike.data.queueEdgeMerge
import example.hq.spike.data.HqUnavailable
import org.json.JSONObject
import java.time.LocalDateTime
import java.time.ZoneOffset
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.async
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import example.hq.spike.data.createTask
import example.hq.spike.data.searchNotes
import example.hq.spike.data.answerDialog
import example.hq.spike.data.sendSessionKeys
import example.hq.spike.data.helpers
import example.hq.spike.data.helperScreen
import example.hq.spike.data.sendHelperText
import example.hq.spike.data.revokeUnsandboxed
import example.hq.spike.data.stopEverything
import example.hq.spike.data.stopHelper
import example.hq.spike.data.followHelper
import example.hq.spike.data.renameHelper
import example.hq.spike.data.startHelper
import example.hq.spike.data.LaneReport
import example.hq.spike.data.EdgeDiffSummary
import example.hq.spike.data.edgeDiff
import example.hq.spike.data.helperHosts
import example.hq.spike.data.laneQuotas
import example.hq.spike.data.SandboxGrant
import example.hq.spike.data.SandboxSummaryResponse
import example.hq.spike.data.sandboxGrantRules
import example.hq.spike.data.sandboxGrantSummary
import example.hq.spike.data.sandboxGrants
import example.hq.spike.data.revokeSandboxGrant

enum class HelperFilter { All, Needs, Working, Finished }

/** Which page a helper is open on: its own page, or the question it is waiting on. */
enum class HelperPage { Detail, Ask }

enum class AttachKind { Note, Task, Repo }

/** Something a helper starts connected to: what HQ knows it by, and what the owner reads. */
data class Attached(val id: String, val title: String)

enum class PickPhase { Searching, Done, Failed }

data class StartForm(
    val job: String = "",
    val harness: String = "claude-code",
    val host: String? = null,
    val hosts: List<HelperHost>? = null,
    val busy: Boolean = false,
    val error: String? = null,
    val note: Attached? = null,
    val task: Attached? = null,
    val repo: Attached? = null,
    val picking: AttachKind? = null,
    val pickQuery: String = "",
    val pickResults: List<Attached> = emptyList(),
    val pickPhase: PickPhase = PickPhase.Searching,
) {
    /** What the picker says while its list is empty: nothing while it still looks, and never "nothing matches" for a search HQ did not answer. */
    val pickSays: Int? get() = when {
        pickResults.isNotEmpty() || pickQuery.isBlank() -> null
        pickPhase == PickPhase.Failed -> R.string.helpers_attach_no_reply
        pickPhase == PickPhase.Done -> R.string.helpers_attach_none
        else -> null
    }

    /** What a closed sheet keeps for the next time it opens: the job and what goes with it, never a half-done search or an old failure. Null when nothing was typed. */
    fun parked(): StartForm? = if (busy || job.isBlank()) null else copy(hosts = null, error = null, picking = null, pickQuery = "", pickResults = emptyList())

    /** The agents installed on the computer chosen. */
    fun chosenAgents(): List<String> = hosts.orEmpty().firstOrNull { it.name == host }?.agents.orEmpty()

    fun attached(kind: AttachKind): Attached? = when (kind) {
        AttachKind.Note -> note
        AttachKind.Task -> task
        AttachKind.Repo -> repo
    }

    fun withAttached(kind: AttachKind, item: Attached?): StartForm = when (kind) {
        AttachKind.Note -> copy(note = item)
        AttachKind.Task -> copy(task = item)
        AttachKind.Repo -> copy(repo = item)
    }
}

data class HelperOpen(
    val id: String,
    val page: HelperPage,
    val screen: List<String> = emptyList(),
    val draft: String = "",
    val sending: Boolean = false,
    val answering: Boolean = false,
    val error: String? = null,
    val menu: Boolean = false,
    val confirmStop: Boolean = false,
    val stopping: Boolean = false,
    val stopError: String? = null,
    val rename: String? = null,
    val raw: Boolean = false,
    val technical: Boolean = false,
    /** "Follow in chat" is waiting on HQ. */
    val following: Boolean = false,
    val grantsOpen: Boolean = false,
    val grantsLoading: Boolean = false,
    val grants: List<SandboxGrant> = emptyList(),
    /** Null until HQ says: an unread list is not an empty one. */
    val standingRules: List<SandboxGrant>? = null,
    val grantsSummary: SandboxSummaryResponse? = null,
    val grantsError: String? = null,
    val revokingGrantId: String? = null,
    val edgeDiff: EdgeDiffSummary? = null,
    /** Opened from "Review Diff": the diff card goes above everything else. */
    val diffFirst: Boolean = false,
    val edgePrUrl: String? = null,
    val edgeBranch: String? = null,
)

data class HelperLine(val text: String)

/** The Stop everything question: working while it runs, and the reason when it did not all go through. */
data class StopEverythingUi(val busy: Boolean = false, val error: String? = null)

data class HelpersUi(
    /** The chat HQ opened to follow a helper; the shell takes it, shows that chat and clears it. */
    val followed: String? = null,
    val loaded: Boolean = false,
    val offline: Boolean = false,
    val rows: List<HelperRow> = emptyList(),
    /** What each blocked helper is asking, read from its screen. */
    val asks: Map<String, BlockedPrompt> = emptyMap(),
    /** The last words on each working helper's screen, for the line under its title. */
    val lastWords: Map<String, String> = emptyMap(),
    val filter: HelperFilter = HelperFilter.All,
    /** Narrows the list to the helpers on one lane (a tap on its row in the lane list); null shows every agent. */
    val lane: String? = null,
    val finishedOpen: Boolean = false,
    val open: HelperOpen? = null,
    val start: StartForm? = null,
    val githubOpen: Boolean = false,
    val github: HqClient.GithubLink? = null,
    val githubError: String? = null,
    /** The owner just came back from connecting GitHub, so the sheet says it worked. */
    val githubJustConnected: Boolean = false,
    /** This phone's HQ runs in standby, which takes no queued work. */
    val hqPaused: Boolean = false,
    val line: HelperLine? = null,
    /** Set while the Stop everything question is on screen. */
    val stopEverything: StopEverythingUi? = null,
    /** What is left of each coding agent's allowance, as last read; null until the first answer. */
    val lanes: LaneReport? = null,
    val now: LocalDateTime = LocalDateTime.now(ZoneOffset.UTC),
    /** The catalogue reader the cards' words come from; the view model sets it and the screen sets it for fixtures. */
    val words: Words? = null,
) {
    val cards: List<HelperCard> get() {
        val w = words ?: return emptyList()
        return rows.filter { !it.archived && (lane == null || Lanes.laneOf(it.harness) == lane) }.map { HelperWords.card(w, it, asks[it.id], now, lastWords[it.id]) }
            .sortedWith(HelperWords.order)
    }
    /** HQ did not answer and no list was ever read, so a blank screen would read as "no helpers". */
    val unanswered: Boolean get() = loaded && offline && rows.isEmpty()
    /** The lane list at the top of the All view: allowance, load and the next step per coding agent. */
    val laneBoard: LaneBoard get() = Lanes.board(lanes, rows)
    fun count(filter: HelperFilter) = cards.count { matches(it, filter) }
    val openCard: HelperCard? get() = open?.let { o -> cards.firstOrNull { it.id == o.id } }
}

fun matches(card: HelperCard, filter: HelperFilter) = when (filter) {
    HelperFilter.All -> true
    HelperFilter.Needs -> card.state == HelperState.NeedsOk
    HelperFilter.Working -> card.state == HelperState.Working
    HelperFilter.Finished -> card.state == HelperState.Finished || card.state == HelperState.Stopped
}

class HelpersActions(
    val onRefresh: () -> Unit = {},
    val onFilter: (HelperFilter) -> Unit = {},
    val onLane: (String?) -> Unit = {},
    val onToggleFinished: () -> Unit = {},
    val onOpen: (String) -> Unit = {},
    val onClose: () -> Unit = {},
    /** The helper and the dialog the button was drawn for: the answer is checked against that dialog, not against whatever is on the list by then. */
    val onAllow: (String, BlockedPrompt?) -> Unit = { _, _ -> },
    val onNotNow: (String, BlockedPrompt?) -> Unit = { _, _ -> },
    val onToggleRaw: () -> Unit = {},
    val onSeeHelper: () -> Unit = {},
    val onSeeAsk: () -> Unit = {},
    val onDraft: (String) -> Unit = {},
    val onSend: () -> Unit = {},
    val onQuick: (String) -> Unit = {},
    val onKey: (String) -> Unit = {},
    val onMenu: (Boolean) -> Unit = {},
    val onTechnical: (Boolean) -> Unit = {},
    val onAskStop: (Boolean) -> Unit = {},
    val onStop: () -> Unit = {},
    val onRevokeUnsandboxed: () -> Unit = {},
    val onRename: (String?) -> Unit = {},
    val onFollow: () -> Unit = {},
    val onFollowedHandled: () -> Unit = {},
    val onSaveRename: () -> Unit = {},
    val onStartOpen: () -> Unit = {},
    val onStartClose: () -> Unit = {},
    val onJob: (String) -> Unit = {},
    val onHarness: (String) -> Unit = {},
    val onNextHost: () -> Unit = {},
    val onRefreshHosts: () -> Unit = {},
    val onStartSubmit: () -> Unit = {},
    val onAttachOpen: (AttachKind) -> Unit = {},
    val onAttachQuery: (String) -> Unit = {},
    val onAttachPick: (AttachKind, Attached) -> Unit = { _, _ -> },
    val onAttachClear: (AttachKind) -> Unit = {},
    val onDismissLine: () -> Unit = {},
    val onGithubOpen: () -> Unit = {},
    val onGithubClose: () -> Unit = {},
    val onGithubRefresh: () -> Unit = {},
    val onGithubConnect: () -> Unit = {},
    val onGithubInstall: () -> Unit = {},
    val onGithubConfirm: (String) -> Unit = {},
    val onGithubDisconnect: () -> Unit = {},
    val onGithubTurnOn: () -> Unit = {},
    val onGrantsOpen: () -> Unit = {},
    val onGrantsClose: () -> Unit = {},
    val onGrantsRefresh: () -> Unit = {},
    val onGrantRevoke: (String) -> Unit = {},
    val onStopEverythingAsk: (Boolean) -> Unit = {},
    val onStopEverything: () -> Unit = {},
    val onApproveMerge: () -> Unit = {},
)

class HelpersViewModel(app: Application) : AndroidViewModel(app) {
    private val client = HqServices.get(app).client
    private val _state = MutableStateFlow(HelpersUi(words = Words.of(app)))
    private val kept = KeptDrafts()
    private var parkedStart: StartForm? = null
    private fun w() = Words.of(getApplication())
    val state: StateFlow<HelpersUi> = _state
    private var frozen = false
    private var screenJob: Job? = null
    private var lineJob: Job? = null
    private val answering = mutableSetOf<String>()
    private val refreshLock = Mutex()
    private var lanesAt = 0L
    @Volatile private var generation = 0
    /** For each helper answered from here: the dialog that was answered, hidden until the screen shows a different one. */
    private val answered = mutableMapOf<String, Pair<List<String>, Long>>()

    /** The number on the Helpers tab: helpers waiting for the owner. */
    val waiting: Int get() = _state.value.copy(lane = null).count(HelperFilter.Needs)

    val actions = HelpersActions(
        onFilter = { f -> _state.update { it.copy(filter = f) } },
        onLane = { l -> _state.update { it.copy(lane = l) } },
        onToggleFinished = { _state.update { it.copy(finishedOpen = !it.finishedOpen) } },
        onOpen = ::open,
        onClose = ::close,
        onAllow = { id, shown -> answer(id, "enter", w().s(R.string.helpers_allowed_once), shown) },
        onNotNow = { id, shown -> answer(id, "esc", w().s(R.string.helpers_not_now_waits), shown) },
        onToggleRaw = { editOpen { it.copy(raw = !it.raw) } },
        onSeeHelper = { editOpen { it.copy(page = HelperPage.Detail) } },
        onSeeAsk = { editOpen { it.copy(page = HelperPage.Ask) } },
        onDraft = { t -> editOpen { it.copy(draft = t, error = null) } },
        onSend = ::sendDraft,
        onQuick = { sendText(it, clearDraft = false) },
        onKey = ::sendKey,
        onMenu = { m -> editOpen { it.copy(menu = m) } },
        onTechnical = { t -> editOpen { it.copy(technical = t, menu = false) } },
        onAskStop = { a -> editOpen { it.copy(confirmStop = a, menu = false, stopping = false, stopError = null) } },
        onStop = ::stop,
        onRevokeUnsandboxed = ::revokeUnsandboxed,
        onRename = { r -> editOpen { it.copy(rename = r?.let(HelperWords::typedLabel), menu = false) } },
        onSaveRename = ::saveRename,
        onFollow = ::follow,
        onApproveMerge = ::approveMerge,
        onFollowedHandled = { _state.update { it.copy(followed = null) } },
        onStartOpen = ::openStart,
        onStartClose = { parkedStart = _state.value.start?.parked(); _state.update { it.copy(start = null) } },
        onJob = { j -> _state.update { s -> s.copy(start = s.start?.copy(job = j, error = null)) } },
        onHarness = ::chooseHarness,
        onNextHost = ::nextHost,
        onRefreshHosts = ::loadHosts,
        onRefresh = { viewModelScope.launch { refresh() } },
        onStartSubmit = ::submitStart,
        onAttachOpen = ::openPicker,
        onAttachQuery = ::searchPicker,
        onAttachPick = { kind, item -> _state.update { s -> s.copy(start = s.start?.withAttached(kind, item)?.copy(picking = null, pickQuery = "", pickResults = emptyList(), error = null)) } },
        onAttachClear = { kind -> _state.update { s -> s.copy(start = s.start?.withAttached(kind, null)?.copy(error = null)) } },
        onDismissLine = { _state.update { it.copy(line = null) } },
        onGithubOpen = { _state.update { it.copy(githubOpen = true, githubError = null) }; refreshGithub() },
        onGithubClose = { _state.update { it.copy(githubOpen = false, githubJustConnected = false) } },
        onGithubRefresh = ::refreshGithub,
        onGithubConnect = { awaitingGithub = true; githubCall { openGithub(client.postJson("/api/github/connect").optString("url")) } },
        onGithubInstall = { awaitingGithub = true; _state.value.github?.installUrl?.let(::openGithub) },
        onGithubConfirm = { repo -> githubCall { client.postJson("/api/github/repos/confirm", JSONObject().put("repo", repo)) } },
        onGithubDisconnect = { githubCall { openGithub(client.postJson("/api/github/disconnect").optString("settings_url")) } },
        onGithubTurnOn = ::turnOnHq,
        onGrantsOpen = ::openGrants,
        onGrantsClose = { editOpen { it.copy(grantsOpen = false, grantsError = null) } },
        onGrantsRefresh = ::refreshGrants,
        onGrantRevoke = ::revokeGrant,
        onStopEverythingAsk = ::askStopEverything,
        onStopEverything = ::stopEverything,
    )

    private fun openGrants() {
        val id = _state.value.open?.id ?: return
        editFor(id) { it.copy(grantsOpen = true, grantsLoading = true, grantsError = null) }
        loadGrants(id)
    }

    private fun refreshGrants() {
        val id = _state.value.open?.takeIf { it.grantsOpen }?.id ?: return
        loadGrants(id)
    }

    private fun loadGrants(sessionId: String) {
        viewModelScope.launch {
            try {
                val list = client.sandboxGrants(sessionId)
                // Rules and summary are best-effort so an older HQ still shows session grants.
                val rules = try { client.sandboxGrantRules() } catch (e: HqUnavailable) { null }
                val summary = try { client.sandboxGrantSummary() } catch (e: HqUnavailable) { null }
                editFor(sessionId) {
                    it.copy(
                        grants = list,
                        standingRules = rules,
                        grantsSummary = summary,
                        grantsLoading = false,
                        grantsError = null,
                    )
                }
            } catch (e: HqUnavailable) {
                editFor(sessionId) { it.copy(grantsLoading = false, grantsError = w().s(R.string.grants_load_failed)) }
            }
        }
    }

    private fun revokeGrant(grantId: String) {
        val open = _state.value.open ?: return
        if (open.revokingGrantId != null) return
        val sessionId = open.id
        editFor(sessionId) { it.copy(revokingGrantId = grantId, grantsError = null) }
        viewModelScope.launch {
            try {
                client.revokeSandboxGrant(grantId)
                val list = try { client.sandboxGrants(sessionId) } catch (e: HqUnavailable) { null }
                val rules = try { client.sandboxGrantRules() } catch (e: HqUnavailable) { null }
                val summary = try { client.sandboxGrantSummary() } catch (e: HqUnavailable) { null }
                editFor(sessionId) {
                    it.copy(
                        revokingGrantId = null,
                        grants = list ?: it.grants,
                        standingRules = rules ?: it.standingRules,
                        grantsSummary = summary ?: it.grantsSummary,
                    )
                }
            } catch (e: HqUnavailable) {
                editFor(sessionId) { it.copy(revokingGrantId = null, grantsError = w().s(R.string.grants_revoke_failed)) }
            }
        }
    }

    private fun turnOnHq() {
        viewModelScope.launch(kotlinx.coroutines.Dispatchers.IO) {
            try {
                example.hq.spike.HubService.switchMode(getApplication(), true)
                _state.update { it.copy(hqPaused = false) }
            } catch (e: java.io.IOException) {
                _state.update { it.copy(githubError = w().s(R.string.github_failed)) }
            }
        }
    }

    /** On a phone that runs its own HQ, standby means no daemon and so no queued work. */
    private fun hqPaused(): Boolean {
        val c = getApplication<Application>()
        if (example.hq.spike.ServerHq.current(c) != null) return false
        val mode = java.io.File(c.filesDir, "mode")
        return try { mode.readText().trim() != "active" } catch (e: java.io.IOException) { true }
    }

    private fun refreshGithub() = githubCall { }

    /** Does `work`, then asks HQ where the connection stands, so the sheet always shows what is true. */
    private fun githubCall(work: suspend () -> Unit) {
        viewModelScope.launch {
            try {
                work()
                val link = client.github()
                val paused = hqPaused()
                val arrived = awaitingGithub && HelperWords.githubConnected(link)
                if (arrived) awaitingGithub = false
                _state.update { it.copy(github = link, hqPaused = paused, githubError = null, githubJustConnected = it.githubJustConnected || arrived) }
            } catch (e: HqUnavailable) {
                _state.update { it.copy(githubError = w().s(R.string.github_failed)) }
            }
        }
    }

    /** Set when the owner leaves for GitHub, so the sheet can say it worked when they come back. */
    private var awaitingGithub = false

    /** The browser's way back after GitHub: hq://helpers/github. */
    fun openGithubAfterConnect() {
        awaitingGithub = true
        actions.onGithubOpen()
    }

    private fun openGithub(url: String) {
        if (url.isBlank() || openCustomTab(getApplication(), url)) return
        _state.update { it.copy(githubError = w().s(R.string.github_no_browser)) }
    }

    /** The Helpers place is on view. */
    @Volatile var looking = false
    private var ticks = 0

    init {
        // Each read asks every busy helper's computer for its screen, so away from the Helpers page it runs far less often.
        viewModelScope.launch { pollWhileShown(POLL_MS, onReturnAfterMs = AFTER_RETURN_MS) { if (!frozen && (looking || _state.value.open != null || ticks++ % QUIET_EVERY == 0)) refresh() } }
        // An open diff card follows the live stream.
        viewModelScope.launch {
            HqServices.get(getApplication()).edgeProgress.sessions.collect { live ->
                val ev = live[_state.value.open?.id] ?: return@collect
                val diff = ev.diffSummary ?: return@collect
                if (!frozen) editOpen { if (it.id == ev.sessionId) it.copy(edgeDiff = diff, edgePrUrl = ev.prUrl ?: it.edgePrUrl) else it }
            }
        }
    }

    fun freeze(fixed: HelpersUi) {
        frozen = true
        _state.value = fixed
    }

    suspend fun refresh() = refreshLock.withLock {
        val started = generation
        val rows = try { client.helpers() } catch (e: HqUnavailable) { null }
        if (frozen) return@withLock
        if (rows == null) {
            _state.update { it.copy(loaded = true, offline = true) }
            return@withLock
        }
        val live = rows.filter { it.status == "running" && it.reachable && it.alive != false }
        // Read together: a screen often comes from another computer, and one after another the list waited for the sum of them.
        val screens = coroutineScope {
            live.filter { it.agentStatus == "blocked" || it.agentStatus == "working" }
                .map { r -> async { r.id to try { client.helperScreen(r.id).lines } catch (e: HqUnavailable) { emptyList<String>() } } }
                .awaitAll().toMap()
        }
        // An answer finished while this read was out, so what it saw is older than the answer: drop it, the next poll is fresh.
        if (frozen || started != generation) return@withLock
        val read = screens.mapNotNull { (id, lines) -> rows.first { it.id == id }.takeIf { it.agentStatus == "blocked" }?.let { HelperWords.blocked(lines)?.let { a -> id to a } } }.toMap()
        val asks = HelperWords.visibleAsks(read, answered, System.currentTimeMillis())
        val words = screens.mapNotNull { (id, lines) -> HelperWords.lastWords(lines)?.let { id to it } }.toMap()
        _state.update { it.copy(loaded = true, offline = false, rows = rows, asks = asks, lastWords = words, now = LocalDateTime.now(ZoneOffset.UTC)) }
        val open = _state.value.open
        if (open != null && rows.none { it.id == open.id && !it.archived }) close()
        readLanes()
    }

    /** The allowances change slowly and the server answers from stored readings, so once a minute is plenty; a failure keeps the last list. */
    private fun readLanes() {
        val now = System.currentTimeMillis()
        if (now - lanesAt < LANES_MS) return
        lanesAt = now
        viewModelScope.launch {
            val report = try { client.laneQuotas() } catch (e: HqUnavailable) { null }
            if (!frozen && report != null) _state.update { it.copy(lanes = report) }
        }
    }

    private fun editOpen(change: (HelperOpen) -> HelperOpen) = _state.update { s -> s.open?.let { s.copy(open = change(it)) } ?: s }

    private fun say(text: String) {
        _state.update { it.copy(line = HelperLine(text)) }
    }

    private fun open(id: String, diffFirst: Boolean = false) {
        val card = _state.value.cards.firstOrNull { it.id == id } ?: return
        val page = if (!diffFirst && card.state == HelperState.NeedsOk && card.ask != null) HelperPage.Ask else HelperPage.Detail
        val liveEdge = HqServices.get(getApplication()).edgeProgress.sessions.value[id]
        keepDraft()
        _state.update {
            it.copy(
                open = HelperOpen(
                    id = id,
                    draft = kept.of(id)[DRAFT].orEmpty(),
                    page = page,
                    diffFirst = diffFirst,
                    edgeDiff = liveEdge?.diffSummary,
                    edgePrUrl = liveEdge?.prUrl,
                    edgeBranch = liveEdge?.branch,
                ),
            )
        }
        watchScreen(id)
        loadEdgeDiffIfNeeded(id)
    }

    private fun loadEdgeDiffIfNeeded(id: String) {
        val row = _state.value.rows.firstOrNull { it.id == id } ?: return
        if (row.harness != "hq-edge") return
        viewModelScope.launch {
            val diff = try { client.edgeDiff(id) } catch (_: HqUnavailable) { null } ?: return@launch
            editFor(id) {
                it.copy(
                    edgeDiff = diff.summary,
                    edgePrUrl = diff.prUrl ?: it.edgePrUrl,
                    edgeBranch = diff.branch.ifBlank { it.edgeBranch },
                )
            }
        }
    }

    /** Routes the owner from the diff card into HQ's `pr_merge` approval flow in chat (never silent merge). */
    private fun approveMerge() {
        val o = _state.value.open ?: return
        val pr = o.edgePrUrl?.takeIf { it.isNotBlank() } ?: return
        viewModelScope.launch {
            val thread = try { client.followHelper(o.id) } catch (e: HqUnavailable) {
                say(HelperWords.followFailed(w(), e.status))
                return@launch
            }
            if (thread.isBlank()) {
                say(HelperWords.followFailed(w(), null))
                return@launch
            }
            val prompt = w().s(R.string.edge_diff_merge_prompt, pr)
            val services = HqServices.get(getApplication())
            if (!services.chatOutbox.queueEdgeMerge(thread, prompt, System.currentTimeMillis())) {
                say(HelperWords.followFailed(w(), null))
                return@launch
            }
            services.chatSender.pump()
            if (_state.value.open?.id == o.id) _state.update { it.copy(followed = thread) }
        }
    }

    /** Opens a helper from outside the list (an Inbox card): its own page, loading the list first when it does not have it yet. */
    fun openSession(id: String, diffFirst: Boolean = false, onMissing: () -> Unit = {}) {
        if (_state.value.cards.any { it.id == id }) {
            open(id, diffFirst)
            // Opened from somewhere else, the list may be some seconds old.
            if (!looking && !frozen) viewModelScope.launch { refresh() }
            return
        }
        viewModelScope.launch {
            refresh()
            if (_state.value.cards.any { it.id == id }) open(id, diffFirst) else { say(w().s(R.string.helpers_not_in_list)); onMissing() }
        }
    }

    private fun close() {
        screenJob?.cancel()
        keepDraft()
        _state.update { it.copy(open = null) }
    }

    /** Keeps the open helper's screen fresh while its page is showing. */
    private fun watchScreen(id: String) {
        screenJob?.cancel()
        screenJob = viewModelScope.launch {
            // Only while the app is in front: a helper's page left open must not read its screen all night.
            pollWhileShown(SCREEN_MS) {
                val lines = try { client.helperScreen(id).lines } catch (e: HqUnavailable) { null }
                if (lines != null && !frozen) editOpen { if (it.id == id) it.copy(screen = lines) else it }
            }
        }
    }

    /**
     * Answers a helper that is waiting through its dialog alert when it has one. Without one, sends enter or esc, but only after a fresh read of its live screen shows the very dialog the
     * owner was shown ([shown], the one the button was drawn for), and, for enter, a highlighted choice that is a plain yes.
     */
    private fun answer(id: String, key: String, done: String, shown: BlockedPrompt?) {
        if (!answering.add(id)) return
        if (_state.value.open?.id == id) editOpen { it.copy(answering = true, error = null) }
        val decision = HelperWords.decisionFor(_state.value.rows, id)
        viewModelScope.launch {
            try {
                if (decision != null) {
                    // HQ raised an alert for this dialog: the server answers that exact one (the yes once it chose) and refuses one that moved on.
                    client.answerDialog(decision.notificationId, if (key == "enter") "approve" else "decline")
                    generation++
                    shown?.let { answered[id] = it.block to System.currentTimeMillis() }
                    closeIfOpen(id)
                    say(done)
                    refresh()
                    return@launch
                }
                // A read of its own, not the poll's: the poll's is cached for a second and could be older than the dialog.
                val screen = client.helperScreen(id, CHECK_LINES)
                val check = HelperWords.checkAnswer(shown, screen.lines, key, screen.live)
                if (check == AnswerCheck.Ok) {
                    client.sendSessionKeys(id, listOf(key))
                    generation++
                    answered[id] = shown!!.block to System.currentTimeMillis()
                    closeIfOpen(id)
                    say(done)
                    refresh()
                } else {
                    refuse(id, HelperWords.checkWords(w(), check))
                }
            } catch (e: HqUnavailable) {
                if (e.message?.contains("HTTP 409") == true) { closeIfOpen(id); say(w().s(if (decision != null) R.string.helpers_already_answered else R.string.helpers_no_longer_running)); refresh() }
                else tell(id, w().s(R.string.helpers_answer_no_reply))
            } finally {
                answering.remove(id)
            }
        }
    }

    private fun closeIfOpen(id: String) {
        if (_state.value.open?.id == id) { screenJob?.cancel(); _state.update { it.copy(open = null) } }
    }

    private suspend fun refuse(id: String, why: String) {
        tell(id, why)
        refresh()
    }

    /** Shows [text] on the open helper's page, or as a line when the answer came from a card on the list. */
    private fun tell(id: String, text: String) {
        if (_state.value.open?.id == id) editOpen { it.copy(answering = false, error = text) } else say(text)
    }

    /** Keeps what was typed to the open helper and not sent, so Back does not drop it. */
    private fun keepDraft() {
        _state.value.open?.let { kept.keep(it.id, mapOf(DRAFT to it.draft)) }
    }

    private fun sendDraft() {
        val text = _state.value.open?.draft?.trim().orEmpty()
        if (text.isNotEmpty()) sendText(text, clearDraft = true)
    }

    /** Edits the open helper's page only if it is still the helper [id] that the work was started for. */
    private fun editFor(id: String, change: (HelperOpen) -> HelperOpen) = editOpen { if (it.id == id) change(it) else it }

    private fun sendText(text: String, clearDraft: Boolean) {
        val id = _state.value.open?.id ?: return
        if (_state.value.open?.sending == true) return
        editOpen { it.copy(sending = true, error = null) }
        viewModelScope.launch {
            try {
                client.sendHelperText(id, text)
                // Words typed after the tap were not sent, so only the sent ones go, on the page and in what was kept when it closed.
                if (clearDraft && kept.of(id)[DRAFT]?.trim() == text) kept.keep(id, emptyMap())
                editFor(id) { it.copy(sending = false, draft = if (clearDraft && it.draft.trim() == text) "" else it.draft) }
                say(w().s(R.string.helpers_sent))
            } catch (e: HqUnavailable) {
                val conflict = e.message?.contains("HTTP 409") == true
                val why = w().s(if (conflict) R.string.helpers_send_refused else R.string.helpers_send_no_reply)
                editFor(id) { it.copy(sending = false, error = why) }
            }
        }
    }

    /** One key into the open helper's terminal, from the keys row. Owners use it when a prompt cannot be answered with Allow once. */
    private fun sendKey(key: String) {
        val id = _state.value.open?.id ?: return
        if (!answering.add(id)) return
        viewModelScope.launch {
            try {
                client.sendSessionKeys(id, listOf(key))
                generation++
                answered.remove(id)
            } catch (e: HqUnavailable) {
                editFor(id) { it.copy(error = w().s(R.string.helpers_key_no_reply)) }
            } finally {
                answering.remove(id)
            }
        }
    }

    private fun stop() {
        val id = _state.value.open?.id ?: return
        if (_state.value.open?.stopping == true) return
        val agent = _state.value.openCard?.agent ?: ""
        val res = getApplication<Application>().resources
        editFor(id) { it.copy(stopping = true, stopError = null) }
        viewModelScope.launch {
            try {
                client.stopHelper(id)
                closeIfOpen(id)
                say(res.getString(R.string.stop_helper_done, agent))
                refresh()
            } catch (e: HqUnavailable) {
                editFor(id) { it.copy(stopping = false, stopError = res.getString(R.string.fail_stop_helper_no_reply, agent)) }
            }
        }
    }

    /** Takes back the approval a helper runs under with its sandbox off. It stops the helper, so it needs no second question: it only makes things safer. */
    private fun revokeUnsandboxed() {
        val id = _state.value.open?.id ?: return
        if (_state.value.open?.stopping == true) return
        val agent = _state.value.openCard?.agent ?: ""
        val res = getApplication<Application>().resources
        editFor(id) { it.copy(stopping = true, stopError = null, menu = false) }
        viewModelScope.launch {
            try {
                client.revokeUnsandboxed(id)
                closeIfOpen(id)
                say(res.getString(R.string.helpers_revoke_unsandboxed_done, agent))
                refresh()
            } catch (e: HqUnavailable) {
                editFor(id) { it.copy(stopping = false, error = res.getString(R.string.helpers_revoke_unsandboxed_failed, agent)) }
            }
        }
    }

    private fun askStopEverything(ask: Boolean) {
        if (_state.value.stopEverything?.busy == true) return
        _state.update { it.copy(stopEverything = if (ask) StopEverythingUi() else null) }
    }

    /** One press takes back everything on the server. A run that did not all go through stays on screen with what was left, and the same button runs it again. */
    private fun stopEverything() {
        if (_state.value.stopEverything?.busy == true) return
        _state.update { it.copy(stopEverything = StopEverythingUi(busy = true)) }
        // One Stop for everything. The phone ends what HQ is driving first, so it works with the server out of reach.
        example.hq.spike.control.PhoneControl.stop(getApplication<Application>())
        viewModelScope.launch {
            try {
                val done = client.stopEverything()
                if (done.complete) {
                    _state.update { it.copy(stopEverything = null) }
                    say(done.summary)
                } else {
                    _state.update { it.copy(stopEverything = StopEverythingUi(error = done.summary)) }
                }
                refresh()
            } catch (e: HqUnavailable) {
                _state.update { it.copy(stopEverything = StopEverythingUi(error = w().s(R.string.stop_everything_failed))) }
            }
        }
    }

    private fun follow() {
        val o = _state.value.open ?: return
        if (o.following) return
        editFor(o.id) { it.copy(following = true, menu = false) }
        viewModelScope.launch {
            val thread = try { client.followHelper(o.id) } catch (e: HqUnavailable) {
                editFor(o.id) { it.copy(following = false) }
                say(HelperWords.followFailed(w(), e.status))
                return@launch
            }
            editFor(o.id) { it.copy(following = false) }
            // Opening the chat closes the helper page, so it is done only if the owner is still looking at this helper.
            if (thread.isBlank()) say(HelperWords.followFailed(w(), null)) else if (_state.value.open?.id == o.id) _state.update { it.copy(followed = thread) }
        }
    }

    private fun saveRename() {
        val o = _state.value.open ?: return
        val id = o.id
        val name = HelperWords.oneLineLabel(o.rename.orEmpty())
        if (name.isEmpty()) { editOpen { it.copy(rename = null) }; return }
        viewModelScope.launch {
            try {
                client.renameHelper(id, name)
                editFor(id) { it.copy(rename = null) }
                refresh()
            } catch (e: HqUnavailable) {
                val why = when {
                    e.message?.contains("HTTP 400") == true -> w().s(R.string.helpers_rename_rejected)
                    e.message?.contains("HTTP 404") == true -> w().s(R.string.helpers_rename_gone)
                    else -> w().s(R.string.helpers_rename_no_reply)
                }
                editFor(id) { it.copy(rename = null, error = why) }
            }
        }
    }

    private fun openStart() {
        _state.update { it.copy(start = parkedStart ?: StartForm()) }
        parkedStart = null
        loadHosts()
        refreshGithub()
    }

    /** Asks HQ where helpers can run. Also when the owner comes back to an open sheet, which may be from pairing a computer. */
    private fun loadHosts() {
        if (_state.value.start == null) return
        viewModelScope.launch {
            val hosts = try { client.helperHosts() } catch (e: HqUnavailable) { null }
            _state.update { s ->
                s.start?.let { f ->
                    // No answer says nothing about the computers, so what the owner chose stays.
                    if (hosts == null) return@let s.copy(start = f.copy(hosts = f.hosts ?: emptyList()))
                    val kept = f.host?.takeIf { name -> hosts.any { it.name == name && it.reachable } }
                    val host = kept ?: hosts.firstOrNull { it.reachable }?.name
                    val next = f.copy(hosts = hosts, host = host)
                    s.copy(start = next.copy(harness = HelperWords.fitHarness(f.harness, next.chosenAgents())))
                } ?: s
            }
        }
    }

    private fun nextHost() = _state.update { s ->
        val f = s.start ?: return@update s
        val reachable = f.hosts.orEmpty().filter { it.reachable }
        if (reachable.size < 2) return@update s
        val next = f.copy(host = reachable[(reachable.indexOfFirst { it.name == f.host } + 1) % reachable.size].name)
        s.copy(start = next.copy(harness = HelperWords.fitHarness(f.harness, next.chosenAgents())))
    }

    private fun chooseHarness(harness: String) = _state.update { s ->
        val f = s.start ?: return@update s
        s.copy(start = f.copy(harness = harness, error = null))
    }

    private var pickJob: Job? = null

    private fun openPicker(kind: AttachKind) {
        pickJob?.cancel()
        val shut = _state.value.start?.picking == kind
        _state.update { s -> s.copy(start = s.start?.copy(picking = if (shut) null else kind, pickQuery = "", pickResults = emptyList())) }
        if (!shut) searchPicker("")
    }

    /** Waits for a pause in typing, so each key press is not a search. */
    private fun searchPicker(query: String) {
        val kind = _state.value.start?.picking ?: return
        _state.update { s -> s.copy(start = s.start?.copy(pickQuery = query, pickPhase = PickPhase.Searching)) }
        pickJob?.cancel()
        pickJob = viewModelScope.launch {
            delay(PICK_PAUSE_MS)
            val found = try { pickerResults(kind, query) } catch (e: HqUnavailable) { null }
            _state.update { s -> s.copy(start = s.start?.takeIf { it.picking == kind }?.copy(pickResults = found.orEmpty(), pickPhase = if (found == null) PickPhase.Failed else PickPhase.Done) ?: s.start) }
        }
    }

    private suspend fun pickerResults(kind: AttachKind, query: String): List<Attached> = when (kind) {
        AttachKind.Note -> if (query.isBlank()) emptyList() else client.searchNotes(query).map { (path, title, _) -> Attached(path, title.ifBlank { path }) }
        AttachKind.Task -> client.searchTasks(query).filter { (_, _, status) -> status != TASK_COMPLETE }.map { (id, title, _) -> Attached(id, title.ifBlank { id }) }
        AttachKind.Repo -> HelperWords.repoChoices(query, _state.value.github?.repos.orEmpty().filter { it.picked }.map { it.repo })
    }

    private fun submitStart() {
        val f = _state.value.start ?: return
        val host = f.host
        if (f.busy || !HelperWords.canStartHelper(f) || host == null) return
        _state.update { it.copy(start = f.copy(busy = true, error = null)) }
        viewModelScope.launch {
            try {
                val id = client.startHelper(f.harness, host, f.job.trim(), HelperWords.oneLineLabel(f.job.ifBlank { f.task?.title.orEmpty() }), f.note?.id, f.task?.id, f.repo?.id)
                _state.update { it.copy(start = null) }
                say(w().s(R.string.helpers_started))
                refresh()
                open(id)
            } catch (e: HqUnavailable) {
                _state.update { s -> s.copy(start = s.start?.copy(busy = false, error = startReason(e))) }
                // A start that took too long may still have started: show what is on the list before the owner tries again.
                if (e.message?.startsWith("HTTP ") != true) refresh()
            }
        }
    }

    private fun startReason(e: HqUnavailable) = when {
        e.message?.contains("HTTP 409") == true -> w().s(R.string.helpers_start_conflict)
        e.message?.contains("HTTP 404") == true -> w().s(R.string.helpers_start_unknown)
        e.message?.contains("HTTP 400") == true -> w().s(R.string.helpers_start_rejected)
        e.message?.startsWith("HTTP ") == true -> w().s(R.string.helpers_start_error)
        else -> w().s(R.string.helpers_start_no_reply)
    }

    private companion object {
        /** The one place a helper's page is typed in, as [KeptDrafts] names it. */
        const val DRAFT = ""
        const val POLL_MS = 8_000L
        /** Away from the Helpers page, one read in this many beats. */
        const val QUIET_EVERY = 5
        const val SCREEN_MS = 5_000L
        const val LANES_MS = 60_000L
        const val LINE_MS = 4_000L
        const val PICK_PAUSE_MS = 250L
        const val TASK_COMPLETE = "complete"
        /** More lines than the poll reads, so the check never shares the poll's cached read. */
        const val CHECK_LINES = 81
    }
}
