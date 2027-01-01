package example.hq.spike.data

import android.content.Context
import android.content.Intent
import android.os.SystemClock
import example.hq.spike.HubService
import example.hq.spike.ServerHq
import example.hq.spike.finance.AndroidSmsReader
import example.hq.spike.finance.AutomaticFinanceImport
import example.hq.spike.finance.FinanceCounts
import example.hq.spike.finance.FinanceImporter
import example.hq.spike.finance.FinanceModule
import example.hq.spike.finance.FinanceObserver
import example.hq.spike.finance.FinancePrefs
import example.hq.spike.finance.FinanceProblem
import example.hq.spike.finance.FinanceUploadException
import example.hq.spike.finance.HqFinancePoster
import example.hq.spike.ui.startup.FirstLaunch
import example.hq.spike.ui.startup.StartRules
import kotlinx.coroutines.withContext
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import example.hq.spike.update.AppVisibility
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.merge
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking

/** The parts of the app that live as long as the process: the client, its socket and the health status. */
class HqServices private constructor(private val app: Context) {
    /** When HQ last answered, or when the wait began: the seconds the start screens show count from here. */
    @Volatile private var downSince = System.currentTimeMillis()

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    val client = HqClient(token = { HubService.token(app) }, onSignedOut = { HubService.recoverToken(app) })

    /** For the thread that polls HQ: a call that is accepted and never answered ends after a few seconds instead of holding up the alerts. */
    val background = HqClient(token = { HubService.token(app) }, onSignedOut = { HubService.recoverToken(app) }, callSeconds = BACKGROUND_CALL_SECONDS)
    val connection = ChatConnection(client, scope)

    /** Chat messages written offline or behind a running reply; [chatSender] sends them when the phone is back online or the reply ends. */
    val chatOutbox = ChatOutbox(java.io.File(app.filesDir, CHAT_OUTBOX_FILE))
    val chatSender = ChatOutboxSender(chatOutbox, send = { e -> connection.sendChat(e.content, e.threadId, e.clientId, files = e.files, source = e.source, marks = SendMarks(topic = e.topic, newStream = e.newStream), shared = e.shared) })

    private val financePrefs = FinancePrefs(app)
    private val smsInbox = AndroidSmsReader(app)
    private val financeImportLock = Any()
    private val _autoImportProblem = MutableStateFlow<FinanceProblem?>(null)
    internal val autoImportProblem: StateFlow<FinanceProblem?> = _autoImportProblem
    internal val financeObserver = FinanceObserver(
        app.contentResolver, financePrefs,
        AutomaticFinanceImport(financePrefs, smsInbox, ::postAutomaticFinance, financeImportLock),
        scope,
    )

    private fun postAutomaticFinance(payload: org.json.JSONObject): FinanceCounts {
        val counts = try {
            FinanceCounts.fromReceipt(runBlocking { background.postFinanceAutoImport(payload) })
        } catch (error: HqUnavailable) {
            _autoImportProblem.value = FinanceProblem.from(error)
            throw FinanceUploadException()
        }
        if (counts == null) {
            _autoImportProblem.value = FinanceProblem.RequestFailed
            throw FinanceUploadException()
        }
        _autoImportProblem.value = null
        return counts
    }

    /** Saves calendar events HQ asks for; it listens on the same socket for as long as the process lives. */
    private val calendarPrefs = example.hq.spike.calendar.CalendarPrefs(app)
    val calendarStore = example.hq.spike.calendar.AndroidCalendarStore(app)
    private val deviceActionModules = listOf<example.hq.spike.deviceactions.DeviceActionModule>(
        example.hq.spike.calendar.CalendarModule(
            example.hq.spike.calendar.CalendarCreator(calendarStore, calendarPrefs, calendarPrefs),
            example.hq.spike.calendar.CalendarLister(example.hq.spike.calendar.AndroidCalendarReader(app)),
            example.hq.spike.calendar.CalendarModifier(example.hq.spike.calendar.AndroidCalendarEditor(app), calendarPrefs),
        ),
        example.hq.spike.contacts.ContactsModule(example.hq.spike.contacts.ContactsSearcher(example.hq.spike.contacts.AndroidContactsReader(app))),
        FinanceModule(FinanceImporter(
            financePrefs, smsInbox, HqFinancePoster(client),
            log = FinancePrefs::androidLog, importLock = financeImportLock,
        )),
    )
    private val deviceActions = example.hq.spike.deviceactions.DeviceActionHandler(
        example.hq.spike.deviceactions.HqDeviceActionLink(client),
        example.hq.spike.deviceactions.DeviceActionRegistry(deviceActionModules),
        gate = example.hq.spike.control.PhoneControl.also { it.attach(app) },
    )

    private val _status = MutableStateFlow<Connection>(Connection.Starting(0, 0, null))

    /** The one Connection state every place reads, decided once here by [ConnectionRules.decide]. */
    val status: StateFlow<Connection> = _status

    private val network = NetworkWatch(app)
    val edgeProgress = example.hq.spike.edge.EdgeProgressCoordinator(app)
    val edgeNetwork = example.hq.spike.edge.EdgeNetworkController(scope) { online ->
        background.notifyEdgeNetwork(online)
    }

    @Volatile private var healthy = false
    @Volatile private var aiFailure: AiStatus? = null
    @Volatile private var lastProbe: ProbeFacts? = null

    private val _inboxMoved = MutableStateFlow(0)

    /** Counts the times something waiting on the owner moved: the socket said so, or it came back after missing what was said. */
    val inboxMoved: StateFlow<Int> = _inboxMoved

    private val _screenMoved = MutableStateFlow(0)

    /** Counts the times HQ said what is being done on a screen changed. */
    val screenMoved: StateFlow<Int> = _screenMoved

    fun screenChanged() = _screenMoved.update { it + 1 }

    /** What the last look at a down HQ found, kept so the state can be decided again each second without another probe. */
    private data class ProbeFacts(val alive: Boolean, val step: Int, val usualMs: Long?)

    /** Free bytes for the app's files while HQ is not answering, for the almost-full line. */
    private val _freeBytes = MutableStateFlow<Long?>(null)
    val freeBytes: StateFlow<Long?> = _freeBytes

    private var sawDown = false
    private var stepFloor = 0
    private var stepMovedAt = System.currentTimeMillis()
    /** The first look that found HQ not answering, on the clock that stops while the phone sleeps, and how many looks have. */
    private var downSinceUptime = 0L
    private var downLooks = 0

    private suspend fun edgePhase(id: String): String? = try {
        client.edgeDiff(id).phase
    } catch (e: HqUnavailable) {
        if (e.status == HTTP_NOT_FOUND) example.hq.spike.edge.EdgeProgressNotification.GONE else null
    }

    init {
        deviceActions.start(scope, connection)
        edgeProgress.start(scope, connection.events)
        edgeNetwork.start(app)
        scope.launch {
            connection.connected.collect { up -> if (up) edgeProgress.reconcile(::edgePhase) }
        }
        // The chat socket is the one event line: a frame that says hq's state moved wakes the alert loop at once, so it can wait long between looks.
        connection.onFrame = { frame ->
            if (ChangeFrames.wakesAlerts(frame)) {
                example.hq.spike.home.HqStateFeed.changed()
                example.hq.spike.ReminderWake.hqMoved()
                example.hq.spike.watches.Watches.poke()
                HubService.wakeAlerts()
            }
            if (ChangeFrames.movesInbox(frame)) _inboxMoved.update { it + 1 }
            if (example.hq.spike.WorkWakeRules.helpersMoved(frame) || example.hq.spike.WorkWakeRules.turnMoved(frame)) example.hq.spike.WorkWake.poke()
        }
        // Edge sessions arrive as frames the coordinator already reads; a change in its map is the work-wake loop's cue.
        scope.launch { edgeProgress.sessions.collect { example.hq.spike.WorkWake.poke() } }
        scope.launch {
            // Down counts too: the launcher should hear that HQ is restarting as soon as the socket closes.
            var was = false
            connection.connected.collect { up ->
                if (up) example.hq.spike.home.HqStateFeed.reconnected() else if (was) example.hq.spike.home.HqStateFeed.changed()
                if (up || was) HubService.wakeAlerts()
                // What moved while the socket was down was never announced, so the waiting cards read again.
                if (up) _inboxMoved.update { it + 1 }
                was = up
            }
        }
        connection.hqStarting = { !healthy && lastProbe?.alive == true }
        // The chat socket waits longer after each failed try. These are the moments it need not: HQ answered again (below, in the health
        // loop), the network came back, or the screen came on.
        scope.launch { network.offlineSince.drop(1).collect { if (it == null) connection.kick() } }
        scope.launch(Dispatchers.IO) { client.warmUp() }
        scope.launch {
            while (true) {
                if (client.healthy()) {
                    if (ServerHq.address(app) == null && StartRules.worthReporting(SystemClock.uptimeMillis() - downSinceUptime, downLooks)) {
                        FaultReports.hqSlow(app.filesDir, stepFloor.coerceAtLeast(1))
                    }
                    downLooks = 0
                    if (!healthy) {
                        financeObserver.refresh(catchUp = true)
                        launch(Dispatchers.IO) { runCatching { FaultReports.send(app, client) } }
                    }
                    if (sawDown) {
                        StartRules.recordStart(app, System.currentTimeMillis() - downSince)
                        connection.kick()
                    }
                    sawDown = false
                    stepFloor = 0
                    healthy = true
                    lastProbe = null
                    _freeBytes.value = null
                    downSince = System.currentTimeMillis()
                    stepMovedAt = downSince
                    FirstLaunch.markDone(app)
                    if (downSince - StartRules.lastAnswer(app) >= ANSWER_MARK_MS) StartRules.markAnswer(app, downSince)
                    recompute()
                    waitForNextLook()
                } else {
                    sawDown = true
                    healthy = false
                    if (downLooks++ == 0) downSinceUptime = SystemClock.uptimeMillis()
                    withContext(Dispatchers.IO) { probe() }
                    recompute()
                    // A start is watched closely for its first seconds: each quarter second sooner that /health is heard is a quarter second
                    // off the wait on the start screen and off the first list. After that, hq is slow or stopped, and a second is enough.
                    delay(if (System.currentTimeMillis() - downSince < CLOSE_WATCH_MS) START_POLL_MS else DOWN_POLL_MS)
                }
            }
        }
        // The 3 s offline wait and the 5 s chat-link wait have no event of their own, so the state is decided again every second, and the
        // chat outbox's clock is read on the same beat: one wake-up for both, not one each. With the screen away it is every few seconds,
        // and the screen coming back decides at once.
        scope.launch { while (true) { delay(beatMs(DOWN_POLL_MS, AWAY_BEAT_MS)); beat() } }
        scope.launch { AppVisibility.onScreen.drop(1).collect { if (it) { connection.kick(); beat() } } }
        scope.launch { connection.events.collect { chatSender.onEvent(it) } }
        // "HQ replied" is posted here and not by the chat screen: the screen is gone once the app is swiped away.
        val replyNotices = example.hq.spike.ui.chat.ReplyNotifier(app, scope) { thread ->
            try {
                background.messages(thread, limit = REPLY_PREVIEW_MESSAGES).lastOrNull { it.role != "user" }?.content
            } catch (e: HqUnavailable) {
                null
            }
        }
        scope.launch { connection.events.collect { if (it is ChatEvent.ReplyNotice) replyNotices.show(it) } }
        scope.launch {
            kotlinx.coroutines.flow.combine(connection.connected, status) { up, s -> up && s !is Connection.Offline }
                .collect { chatSender.setReady(it) }
        }
    }

    /**
     * The wait between two health looks at a hq that answers. While the chat socket is up it is the watch: it closes at once when hq
     * stops, and the next look happens then, so a restart shorter than the usual wait is still seen, and the socket is told the moment
     * HQ answers again. With the screen away a look on a timer finds nothing the socket has not, so it waits a minute, or until the
     * socket closes or the screen comes back.
     */
    private suspend fun waitForNextLook() {
        val usual = beatMs(LIVE_POLL_MS, AWAY_LIVE_POLL_MS)
        if (!connection.connected.value) {
            delay(usual)
            return
        }
        if (AppVisibility.visible) {
            withTimeoutOrNull(usual) { connection.connected.first { !it } }
            return
        }
        withTimeoutOrNull(LINKED_AWAY_POLL_MS) {
            merge(connection.connected.filter { !it }, AppVisibility.onScreen.filter { it }).first()
        }
    }

    private fun beat() {
        financeObserver.refresh()
        recompute()
        chatSender.tick()
    }

    /** Reads the four steps once: the hub service, hq's process, its port. */
    private fun probe() {
        val now = System.currentTimeMillis()
        val alive = HubService.hqAlive()
        val raw = StartRules.step(HubService.hubUp(), alive, alive && portOpen())
        val preparing = HubService.preparing()
        if (!alive) stepFloor = 0
        val step = maxOf(raw, stepFloor)
        if (step != stepFloor) stepMovedAt = now
        stepFloor = step
        _freeBytes.value = freeSpace()
        lastProbe = ProbeFacts(alive || preparing || HubService.lastExit(app) == null, step, StartRules.usual(StartRules.starts(app))?.times(MS_PER_SECOND))
    }

    /** The AI state HQ reported on its signed-in route; a good answer clears it. Read when the sheet opens and after a failed turn. */
    suspend fun refreshAi() {
        aiFailure = client.aiStatus()?.takeIf { !it.answering }
        recompute()
    }

    /** Decides the one state from everything the phone knows now. The first true row wins (rules section 1). */
    fun recompute() {
        val now = System.currentTimeMillis()
        val probe = lastProbe
        if (connection.connected.value || !healthy) socketDownSince = 0L else if (socketDownSince == 0L) socketDownSince = now
        val socketDown = socketDownSince
        val before = _status.value
        _status.value = ConnectionRules.decide(
            ConnectionInputs(
                nowMs = now, processAlive = if (healthy) true else probe?.alive ?: true,
                restarting = (!healthy && HubService.restarting()) || (!connection.connected.value && connection.restarting(now)),
                startStep = if (healthy) null else (probe?.step ?: 1) - 1, startedAtMs = downSince, stepMovedAtMs = if (healthy) null else stepMovedAt,
                usualStartMs = probe?.usualMs ?: StartRules.usual(StartRules.starts(app))?.times(MS_PER_SECOND),
                serverSignedOut = ServerHq.signedOut(app) && ServerHq.address(app) != null,
                serverUnreachableSinceMs = ServerHq.unreachableSince(app),
                socketDownSinceMs = socketDown.takeIf { it > 0 && now - it >= SOCKET_GRACE_MS },
                offlineSinceMs = network.offlineSince.value,
                aiFailingService = aiFailure?.failingService, aiFailingAtMs = aiFailure?.failedAtMs, aiFailingKind = aiFailure?.kind,
            ),
        )
        // The notice in the shade waits long with the screen away; a changed state is what it is waiting for.
        if (_status.value != before) HubService.wakeNotice()
    }

    @Volatile private var socketDownSince = 0L

    private fun portOpen(): Boolean = try {
        java.net.Socket().use { it.connect(java.net.InetSocketAddress("127.0.0.1", example.hq.spike.BuildConfig.HQ_PORT), PORT_TIMEOUT_MS) }
        true
    } catch (e: java.io.IOException) { false }

    /** What Android would let the app write, counting what it can clear on its own; the app's own files folder if that is not known. */
    private fun freeSpace(): Long = try {
        val sm = app.getSystemService(android.os.storage.StorageManager::class.java)
        sm.getAllocatableBytes(sm.getUuidForPath(app.filesDir))
    } catch (e: java.io.IOException) { app.filesDir.usableSpace }
    // A phone that cannot name the volume answers with nothing: that must not end the app from the status thread.
    catch (e: RuntimeException) { app.filesDir.usableSpace }

    /** "Try again": the wait starts over from now. */
    fun restartWait() {
        downSince = System.currentTimeMillis()
        stepFloor = 0
        stepMovedAt = downSince
        lastProbe = null
        recompute()
    }

    companion object {
        private const val BACKGROUND_CALL_SECONDS = 10L
        const val CHAT_OUTBOX_FILE = "chat_outbox.json"
        private const val REPLY_PREVIEW_MESSAGES = 10
        private const val LIVE_POLL_MS = 5_000L
        private const val DOWN_POLL_MS = 1_000L
        private const val HTTP_NOT_FOUND = 404
        private const val START_POLL_MS = 250L
        private const val CLOSE_WATCH_MS = 20_000L

        /** With the screen away nothing is drawn from these: the state is decided again every few seconds, and a healthy hq is asked half as often. */
        private const val AWAY_BEAT_MS = 10_000L
        private const val AWAY_LIVE_POLL_MS = 15_000L
        private const val LINKED_AWAY_POLL_MS = 60_000L
        private const val ANSWER_MARK_MS = 60_000L
        private const val PORT_TIMEOUT_MS = 300
        private const val SOCKET_GRACE_MS = 5_000L
        private const val MS_PER_SECOND = 1_000L
        @Volatile private var instance: HqServices? = null

        fun get(context: Context): HqServices = instance ?: synchronized(this) {
            instance ?: HqServices(context.applicationContext).also { instance = it }
        }

        /** The hub service is what runs hq. Every screen that can be the first one opened starts it, or nothing answers. */
        fun ensureHubRunning(context: Context) {
            // Already in the foreground: starting it again re-posts the running notice, which a paired watch shows as a buzz on every open.
            if (HubService.hubUp()) return
            context.startForegroundService(Intent(context, HubService::class.java))
        }
    }
}
