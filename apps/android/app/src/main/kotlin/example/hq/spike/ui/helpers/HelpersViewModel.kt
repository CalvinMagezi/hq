package example.hq.spike.ui.helpers

import android.app.Application
import androidx.lifecycle.AndroidViewModel
import example.hq.spike.R
import example.hq.spike.ui.shell.Words
import androidx.lifecycle.viewModelScope
import example.hq.spike.data.HqClient
import example.hq.spike.data.HqClient.HelperHost
import example.hq.spike.data.HqClient.HelperRow
import example.hq.spike.data.HqServices
import example.hq.spike.data.pollWhileShown
import example.hq.spike.data.HqUnavailable
import org.json.JSONObject
import java.time.LocalDateTime
import java.time.ZoneOffset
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
import example.hq.spike.data.helperHosts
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
) {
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
    val standingRules: List<SandboxGrant> = emptyList(),
    val grantsSummary: SandboxSummaryResponse? = null,
    val grantsError: String? = null,
    val revokingGrantId: String? = null,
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
    /** HQ's own edge worker on this phone: its newest runs, shown with the helpers. */
    val edgeRuns: List<HqClient.EdgeRun> = emptyList(),
    /** What each blocked helper is asking, read from its screen. */
    val asks: Map<String, BlockedPrompt> = emptyMap(),
    /** The last words on each working helper's screen, for the line under its title. */
    val lastWords: Map<String, String> = emptyMap(),
    val filter: HelperFilter = HelperFilter.All,
    val finishedOpen: Boolean = false,
    val open: HelperOpen? = null,
    val start: StartForm? = null,
    val githubOpen: Boolean = false,
    /** The ask id of the coding job whose page is open. */
    val openJob: String? = null,
    val jobNote: String = "",
    val github: HqClient.GithubLink? = null,
    val githubError: String? = null,
    val taskBudgetUsd: Double = 0.0,
    val githubRepo: String? = null,
    val githubJob: String = "",
    val githubStarted: Boolean = false,
    /** The owner just came back from connecting GitHub, so the sheet says it worked. */
    val githubJustConnected: Boolean = false,
    /** This phone's HQ runs in standby, which takes no queued work. */
    val hqPaused: Boolean = false,
    val line: HelperLine? = null,
    /** Set while the Stop everything question is on screen. */
    val stopEverything: StopEverythingUi? = null,
    val now: LocalDateTime = LocalDateTime.now(ZoneOffset.UTC),
    /** The catalogue reader the cards' words come from; the view model sets it and the screen sets it for fixtures. */
    val words: Words? = null,
) {
    val cards: List<HelperCard> get() {
        val w = words ?: return emptyList()
        return (rows.filter { !it.archived }.map { HelperWords.card(w, it, asks[it.id], now, lastWords[it.id]) } + edgeRuns.map { HelperWords.edgeCard(w, it, now) })
            .sortedWith(HelperWords.order)
    }
    /** HQ did not answer and no list was ever read, so a blank screen would read as "no helpers". */
    val unanswered: Boolean get() = loaded && offline && rows.isEmpty() && edgeRuns.isEmpty()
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
    val onGithubRepo: (String) -> Unit = {},
    val onGithubJob: (String) -> Unit = {},
    val onGithubStart: () -> Unit = {},
    val onGithubTurnOn: () -> Unit = {},
    val onJobClose: () -> Unit = {},
    val onJobNote: (String) -> Unit = {},
    val onJobControl: (String) -> Unit = {},
    val onJobChat: () -> Unit = {},
    val onGrantsOpen: () -> Unit = {},
    val onGrantsClose: () -> Unit = {},
    val onGrantsRefresh: () -> Unit = {},
    val onGrantRevoke: (String) -> Unit = {},
    val onStopEverythingAsk: (Boolean) -> Unit = {},
    val onStopEverything: () -> Unit = {},
)

class HelpersViewModel(app: Application) : AndroidViewModel(app) {
    private val client = HqServices.get(app).client
    private val _state = MutableStateFlow(HelpersUi(words = Words.of(app)))
    private fun w() = Words.of(getApplication())
    val state: StateFlow<HelpersUi> = _state
    private var frozen = false
    private var screenJob: Job? = null
    private var lineJob: Job? = null
    private val answering = mutableSetOf<String>()
    private val refreshLock = Mutex()
    @Volatile private var generation = 0
    /** For each helper answered from here: the dialog that was answered, hidden until the screen shows a different one. */
    private val answered = mutableMapOf<String, Pair<List<String>, Long>>()

    /** The number on the Helpers tab: helpers waiting for the owner. */
    val waiting: Int get() = _state.value.count(HelperFilter.Needs)

    val actions = HelpersActions(
        onFilter = { f -> _state.update { it.copy(filter = f) } },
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
        onFollowedHandled = { _state.update { it.copy(followed = null) } },
        onStartOpen = ::openStart,
        onStartClose = { _state.update { it.copy(start = null) } },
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
        onGithubClose = { _state.update { it.copy(githubOpen = false, githubStarted = false, githubJustConnected = false) } },
        onGithubRefresh = ::refreshGithub,
        onGithubConnect = { awaitingGithub = true; githubCall { openGithub(client.postJson("/api/github/connect").optString("url")) } },
        onGithubInstall = { awaitingGithub = true; _state.value.github?.installUrl?.let(::openGithub) },
        onGithubConfirm = { repo -> githubCall { client.postJson("/api/github/repos/confirm", JSONObject().put("repo", repo)) } },
        onGithubDisconnect = { githubCall { openGithub(client.postJson("/api/github/disconnect").optString("settings_url")) } },
        onGithubRepo = { r -> _state.update { it.copy(githubRepo = r) } },
        onGithubJob = { j -> _state.update { it.copy(githubJob = j, githubStarted = false, githubError = null) } },
        onGithubStart = ::startGithubJob,
        onGithubTurnOn = ::turnOnHq,
        onJobClose = { _state.update { it.copy(openJob = null, jobNote = "") } },
        onJobNote = { n -> _state.update { it.copy(jobNote = n) } },
        onJobControl = ::controlJob,
        onJobChat = ::openJobChat,
        onGrantsOpen = ::openGrants,
        onGrantsClose = { editOpen { it.copy(grantsOpen = false, grantsError = null) } },
        onGrantsRefresh = ::refreshGrants,
        onGrantRevoke = ::revokeGrant,
        onStopEverythingAsk = ::askStopEverything,
        onStopEverything = ::stopEverything,
    )

    private fun openRun() = _state.value.let { s -> s.edgeRuns.firstOrNull { it.askId == s.openJob } }

    private fun openJobChat() {
        val thread = openRun()?.threadId ?: return
        _state.update { it.copy(openJob = null, jobNote = "", followed = thread) }
    }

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
                val rules = try { client.sandboxGrantRules() } catch (e: HqUnavailable) { emptyList() }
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

    /** One of the owner's controls on a job, by the action names of `POST /api/coder/{action}`. */
    private fun controlJob(action: String) {
        val run = openRun() ?: return
        val body = org.json.JSONObject().put("task", run.taskId).put("text", _state.value.jobNote.trim())
        viewModelScope.launch {
            try {
                client.postJson("/api/coder/$action", body)
                _state.update { it.copy(jobNote = "", githubError = null) }
                refresh()
            } catch (e: HqUnavailable) {
                _state.update { it.copy(githubError = w().s(R.string.github_failed)) }
            }
        }
    }

    private fun startGithubJob() {
        val s = _state.value
        val link = s.github ?: return
        val repo = HelperWords.chosenRepo(s.githubRepo, link.repos.filter { it.picked }.map { it.repo }) ?: return
        val job = s.githubJob.trim()
        if (job.isEmpty() || startingJob) return
        startingJob = true
        githubCall {
            try {
                // Pressing Start with the budget in view is the owner's yes to the first task.
                if (!link.firstTaskConfirmed) client.postJson("/api/github/first-task")
                client.createTask(HelperWords.githubTask(repo, job))
                _state.update { it.copy(githubJob = "", githubStarted = true) }
            } finally {
                startingJob = false
            }
        }
    }

    /** A second tap while the first is on its way would queue, and pay for, the job twice. */
    private var startingJob = false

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
                val budget = client.edgeWorker().taskBudgetUsd
                val paused = hqPaused()
                val arrived = awaitingGithub && HelperWords.coderReady(link)
                if (arrived) awaitingGithub = false
                _state.update { it.copy(github = link, taskBudgetUsd = budget, hqPaused = paused, githubError = null, githubJustConnected = it.githubJustConnected || arrived) }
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

    init {
        viewModelScope.launch { pollWhileShown(POLL_MS) { if (!frozen) refresh() } }
    }

    fun freeze(fixed: HelpersUi) {
        frozen = true
        _state.value = fixed
    }

    /** Opens a helper that is waiting for the owner on its question; used when an alert or a card points here. */
    fun openAsking() {
        _state.value.cards.firstOrNull { it.state == HelperState.NeedsOk }?.let { open(it.id) }
    }

    suspend fun refresh() = refreshLock.withLock {
        val started = generation
        val rows = try { client.helpers() } catch (e: HqUnavailable) { null }
        // The worker's runs are extra: when HQ does not say, the list keeps the last ones it had.
        val edge = if (rows != null) try { client.edgeWorker().runs } catch (e: HqUnavailable) { null } else null
        if (frozen) return@withLock
        if (rows == null) {
            _state.update { it.copy(loaded = true, offline = true) }
            return@withLock
        }
        val live = rows.filter { it.status == "running" && it.reachable && it.alive != false }
        val screens = live.filter { it.agentStatus == "blocked" || it.agentStatus == "working" }.associate { r ->
            r.id to try { client.helperScreen(r.id).lines } catch (e: HqUnavailable) { emptyList() }
        }
        // An answer finished while this read was out, so what it saw is older than the answer: drop it, the next poll is fresh.
        if (frozen || started != generation) return@withLock
        val read = screens.mapNotNull { (id, lines) -> rows.first { it.id == id }.takeIf { it.agentStatus == "blocked" }?.let { HelperWords.blocked(lines)?.let { a -> id to a } } }.toMap()
        val asks = HelperWords.visibleAsks(read, answered, System.currentTimeMillis())
        val words = screens.mapNotNull { (id, lines) -> HelperWords.lastWords(lines)?.let { id to it } }.toMap()
        _state.update { it.copy(loaded = true, offline = false, rows = rows, edgeRuns = edge ?: it.edgeRuns, asks = asks, lastWords = words, now = LocalDateTime.now(ZoneOffset.UTC)) }
        val open = _state.value.open
        if (open != null && rows.none { it.id == open.id && !it.archived }) close()
    }

    private fun editOpen(change: (HelperOpen) -> HelperOpen) = _state.update { s -> s.open?.let { s.copy(open = change(it)) } ?: s }

    private fun say(text: String) {
        _state.update { it.copy(line = HelperLine(text)) }
    }

    private fun open(id: String) {
        // A run of HQ's own worker has no terminal to show: it opens its job page.
        if (id.startsWith(HelperWords.EDGE_PREFIX)) {
            _state.update { it.copy(openJob = id.removePrefix(HelperWords.EDGE_PREFIX)) }
            return
        }
        val card = _state.value.cards.firstOrNull { it.id == id } ?: return
        val page = if (card.state == HelperState.NeedsOk && card.ask != null) HelperPage.Ask else HelperPage.Detail
        _state.update { it.copy(open = HelperOpen(id, page)) }
        watchScreen(id)
    }

    /** Opens a helper from outside the list (an Inbox card): its own page, loading the list first when it does not have it yet. */
    fun openSession(id: String) {
        if (_state.value.cards.any { it.id == id }) { open(id); return }
        viewModelScope.launch {
            refresh()
            if (_state.value.cards.any { it.id == id }) open(id) else say(w().s(R.string.helpers_not_in_list))
        }
    }

    private fun close() {
        screenJob?.cancel()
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
                editFor(id) { it.copy(sending = false, draft = if (clearDraft) "" else it.draft) }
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
        _state.update { it.copy(start = StartForm()) }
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

    /** HQ Coder's only repositories are the ones the App may touch, so a repository picked for another helper does not carry over. */
    private fun chooseHarness(harness: String) = _state.update { s ->
        val f = s.start ?: return@update s
        val coderChanged = (harness == HelperWords.HQ_CODER) != (f.harness == HelperWords.HQ_CODER)
        s.copy(start = f.copy(harness = harness, error = null, repo = if (coderChanged) null else f.repo, picking = if (coderChanged) null else f.picking))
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
        _state.update { s -> s.copy(start = s.start?.copy(pickQuery = query)) }
        pickJob?.cancel()
        pickJob = viewModelScope.launch {
            delay(PICK_PAUSE_MS)
            val found = try { pickerResults(kind, query) } catch (e: HqUnavailable) { emptyList() }
            _state.update { s -> s.copy(start = s.start?.takeIf { it.picking == kind }?.copy(pickResults = found) ?: s.start) }
        }
    }

    private suspend fun pickerResults(kind: AttachKind, query: String): List<Attached> = when (kind) {
        AttachKind.Note -> if (query.isBlank()) emptyList() else client.searchNotes(query).map { (path, title, _) -> Attached(path, title.ifBlank { path }) }
        AttachKind.Task -> client.searchTasks(query).filter { (_, _, status) -> status != TASK_COMPLETE }.map { (id, title, _) -> Attached(id, title.ifBlank { id }) }
        AttachKind.Repo -> HelperWords.repoChoices(query, _state.value.github?.repos.orEmpty().filter { it.picked }.map { it.repo })
    }

    /** HQ Coder takes the job on HQ itself: a task keeps its own words, otherwise the words typed here become one. */
    private fun submitCoder(f: StartForm) {
        val link = _state.value.github ?: return
        val repo = HelperWords.coderRepo(f, link) ?: return
        if (f.busy) return
        val body = JSONObject().put("repo", repo)
        if (f.task != null) body.put("tasks", org.json.JSONArray().put(f.task.id)) else body.put("job", f.job.trim())
        f.note?.let { body.put("notes", org.json.JSONArray().put(it.id)) }
        _state.update { it.copy(start = f.copy(busy = true, error = null)) }
        viewModelScope.launch {
            try {
                // Pressing Start with the budget in view is the owner's yes to the first task.
                if (!link.firstTaskConfirmed) client.postJson("/api/github/first-task")
                client.postJson("/api/coder/start", body)
                _state.update { it.copy(start = null) }
                say(w().s(R.string.helpers_coder_started))
                refresh()
            } catch (e: HqUnavailable) {
                val why = if (e.status == HTTP_CONFLICT) R.string.helpers_coder_public_note else R.string.github_failed
                _state.update { s -> s.copy(start = s.start?.copy(busy = false, error = w().s(why))) }
            }
        }
    }

    private fun submitStart() {
        val f = _state.value.start ?: return
        if (f.harness == HelperWords.HQ_CODER) { submitCoder(f); return }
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
        const val POLL_MS = 8_000L
        const val SCREEN_MS = 5_000L
        const val LINE_MS = 4_000L
        const val PICK_PAUSE_MS = 250L
        const val HTTP_CONFLICT = 409
        const val TASK_COMPLETE = "complete"
        /** More lines than the poll reads, so the check never shares the poll's cached read. */
        const val CHECK_LINES = 81
    }
}
