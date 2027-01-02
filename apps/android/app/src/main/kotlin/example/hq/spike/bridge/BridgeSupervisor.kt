package example.hq.spike.bridge

import android.content.Context
import android.os.Build
import android.util.Log
import example.hq.spike.HubService
import example.hq.spike.KeyVault
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update

/**
 * Runs `hq bridge run` as a child of the app and keeps it running while the owner has paired devices
 * allowed in. It lives inside the hub's foreground service ([example.hq.spike.HubService]) so the
 * bridge connection stays up with the app in the background. Whatever later carries the edge stream
 * (workstream W1) is another protocol on the same child and needs no new service.
 *
 * Off by default. The child binds a UDP socket and accepts paired devices, so it runs only after the
 * owner turned "Paired devices" on (pairing a first device does that), and stops when they turn it off.
 */
object BridgeSupervisor {
    private const val TAG = "HQBRIDGE"
    private const val PREFS = "bridge"
    private const val KEY_ENABLED = "enabled"
    private const val RELAY_FILE = "bridge_relay"
    private const val DEFAULT_RELAY = "default"
    private const val BACKOFF_MIN_MS = 2_000L
    private const val BACKOFF_MAX_MS = 60_000L
    private const val STABLE_RUN_MS = 60_000L
    private const val QUIT_WAIT_MS = 3_000L
    private const val MAX_LOG_BYTES = 1L shl 20
    private const val NAME_MAX_CHARS = 40
    /** The paired phone whose HQ this phone shows: one device id on one line, absent while it shows its own. */
    private const val FOLLOW_FILE = "follow"
    /** How long a phone that was just added keeps asking: the hub lists it only when its HQ has started again. */
    const val FOLLOW_WAIT_SECS = 90
    private const val FOLLOW_ID_CHARS = 64

    private val flow = MutableStateFlow(BridgeState())
    val state: StateFlow<BridgeState> = flow.asStateFlow()

    private val lock = Any()
    private val generation = AtomicInteger()
    private val writes = Executors.newSingleThreadExecutor { r -> Thread(r, "bridge-writer").apply { isDaemon = true } }

    @Volatile private var process: Process? = null
    /** The child was ended to start it again with a new setting, so the next start does not wait as it does after a crash. */
    @Volatile private var restartAsked = false
    /** Off only for a measurement (see PairingActivity): the bridge then never hears of a network change. */
    @Volatile var watchNetwork = true
    private var appContext: Context? = null
    /** Running for one pairing, without the owner having turned "Paired devices" on: it is remembered only once a pairing succeeds. */
    @Volatile private var temporary = false

    fun isEnabled(context: Context): Boolean = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(KEY_ENABLED, false)

    private fun remember(context: Context, on: Boolean) = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putBoolean(KEY_ENABLED, on).apply()

    /** The owner's switch: on or off for good (it is remembered), and the child starts or stops now. */
    fun setEnabled(context: Context, on: Boolean) {
        remember(context, on)
        temporary = false
        flow.update { it.copy(enabled = on) }
        if (on) start(context) else stop()
    }

    /**
     * Runs the child for one pairing without remembering anything: a hostile link that is confirmed, or a
     * code shown and never used, leaves the bridge off as it was. A pairing that succeeds remembers it.
     */
    fun startForPairing(context: Context) {
        if (!isEnabled(context)) temporary = true
        start(context)
    }

    /** After a pairing that did not happen: stop the child again unless the owner has it on. */
    fun stopUnlessEnabled(context: Context) {
        synchronized(lock) {
            if (isEnabled(context)) return
            temporary = false
        }
        flow.update { it.copy(enabled = false) }
        stop()
    }

    /** Called when the service starts. Does nothing while neither the owner nor a pairing in progress wants the bridge. */
    fun start(context: Context) {
        val app = context.applicationContext
        val wanted = isEnabled(app) || temporary
        flow.update { it.copy(enabled = wanted) }
        if (!wanted) return
        synchronized(lock) {
            if (appContext != null) return
            appContext = app
            val gen = generation.incrementAndGet()
            Thread({ supervise(app, gen) }, "bridge-supervisor").apply { isDaemon = true }.start()
        }
    }

    /**
     * Called when the service ends or the owner turns the bridge off. Does not wait for the child: the supervisor
     * thread ends it, and a watchdog kills it if it has not gone after [QUIT_WAIT_MS], so "off" means off.
     */
    fun stop() {
        val child: Process?
        synchronized(lock) {
            if (appContext == null) return
            appContext = null
            generation.incrementAndGet()
            child = process
        }
        WarmRhythm.stop()
        flow.update(BridgeReducer::stopped)
        send(BridgeWire.quit())
        child?.let { Thread({ if (!it.waitFor(QUIT_WAIT_MS, TimeUnit.MILLISECONDS)) it.destroyForcibly() }, "bridge-watchdog").apply { isDaemon = true }.start() }
    }

    /** Sends one command line. False when the child is not running. */
    fun send(line: String): Boolean {
        val child = process ?: return false
        writes.execute {
            runCatching {
                child.outputStream.write((line + "\n").toByteArray(Charsets.UTF_8))
                child.outputStream.flush()
            }.onFailure { Log.w(TAG, "could not write to the bridge: ${it.javaClass.simpleName}") }
        }
        return true
    }

    /** [show]: a code for adding a phone. The one that pairs on it is let show this HQ, on the same confirm. */
    fun openTicket(show: Boolean = false, ttlSecs: Int = BridgeWire.DEFAULT_TICKET_SECS): Boolean = send(BridgeWire.open(ttlSecs, show = show))
    /** Ends the ticket on show and a join in progress. */
    fun cancelPairing(): Boolean = send(BridgeWire.cancel())
    fun submitDigits(typed: String): Boolean = send(BridgeWire.digits(typed))
    fun join(link: String): Boolean {
        flow.update { it.copy(join = JoinState.Connecting) }
        val sent = send(BridgeWire.join(link))
        // A child that is not running will never answer: say so instead of waiting for it.
        if (!sent) flow.update { it.copy(join = JoinState.Failed("The bridge is not running. Try again in a moment.")) }
        return sent
    }
    fun refreshPeers(): Boolean = send(BridgeWire.peers())

    /** Registers this phone with an edge from the link its `hq edge invite` shows; the digits come back in [BridgeState.edge]. */
    fun registerEdge(link: String, replace: Boolean = false, also: Boolean = false): Boolean {
        flow.update { it.copy(edge = EdgeState.Connecting) }
        val sent = send(BridgeWire.edgeRegister(link, replace, also))
        if (!sent) flow.update { it.copy(edge = EdgeState.Failed(BridgeReducer.BRIDGE_STOPPED)) }
        return sent
    }
    fun forgetEdge(): Boolean = send(BridgeWire.edgeForget())
    fun enableConnector(): Boolean = send(BridgeWire.connectorEnable(agreeToCaTerms = true))
    fun disableConnector(): Boolean = send(BridgeWire.connectorDisable())
    fun refreshConnector(): Boolean = send(BridgeWire.connectorStatus())
    fun armConnector(): Boolean = send(BridgeWire.connectorArm())
    fun disarmConnector(): Boolean = send(BridgeWire.connectorDisarm())
    fun revokeGrant(id: String): Boolean = send(BridgeWire.connectorRevoke(id))
    fun resumeGrant(id: String): Boolean = send(BridgeWire.connectorResume(id))
    /** Disconnects every client, then switches the connector off in the config. */
    fun turnConnectorOff(): Boolean = send(BridgeWire.connectorOff()) && send(BridgeWire.connectorDisable())
    fun refreshEdge(): Boolean = send(BridgeWire.edgeStatus())
    fun serveSite(domain: String, port: Int): Boolean = send(BridgeWire.siteServe(domain, port, agreeToCaTerms = true))
    fun stopSite(): Boolean = send(BridgeWire.siteStop())
    fun refreshSite(): Boolean = send(BridgeWire.siteStatus())
    fun dropEdgeResult() = flow.update(BridgeReducer::resetEdge)
    fun revoke(id: String): Boolean = send(BridgeWire.revoke(id))
    fun ping(id: String): Boolean = send(BridgeWire.ping(id))
    fun networkChanged(): Boolean = send(BridgeWire.networkChange())
    fun forgetJoin() = flow.update(BridgeReducer::resetJoin)

    /** On the phone that holds HQ: let the paired phone [id] show it, or stop letting it. The bridge and HQ start again when it is done. */
    fun allowFollower(id: String, allow: Boolean): Boolean = isDeviceId(id) && send(BridgeWire.followAllow(id, allow))

    /** Lets [id] keep a live copy of this HQ, or stops it. */
    fun allowStandby(id: String, allow: Boolean): Boolean = isDeviceId(id) && send(BridgeWire.standbyAllow(id, allow))

    fun allowFacts(id: String, allow: Boolean): Boolean = isDeviceId(id) && send(BridgeWire.factsAllow(id, allow))
    fun allowApps(id: String, allow: Boolean): Boolean = isDeviceId(id) && send(BridgeWire.appsAllow(id, allow))
    fun allowHotspot(id: String, allow: Boolean): Boolean = isDeviceId(id) && send(BridgeWire.hotspotAllow(id, allow))

    /**
     * On the phone that shows another's HQ: remember [id] as the phone to show and ask it for its sign-in. The bridge is turned on
     * if it is off (the owner asked for this), and the ask is sent the moment it is ready. Returns false for something that is not a device id.
     */
    fun startFollowing(context: Context, id: String, waitSecs: Int = 0): Boolean {
        val device = id.trim().lowercase()
        if (!isDeviceId(device)) return false
        if (runCatching { File(context.filesDir, FOLLOW_FILE).writeText(device) }.isFailure) return false
        flow.update { it.copy(follow = FollowState.Asking(device)) }
        setEnabled(context, true)
        if (state.value.running) send(BridgeWire.followRequest(device, waitSecs))
        return true
    }

    /** Ends the child so the supervisor starts it again: it holds the database it opened, even after that file is replaced. */
    fun restartBridge() {
        val child = process ?: return
        restartAsked = true
        child.destroy()
    }

    /** Forgets the answer to an earlier ask for a planned move, so the next one is waited for fresh. */
    fun resetHandover() = flow.update { it.copy(handover = HandoverState.Asking) }

    /** Back to this phone's own HQ. */
    fun stopFollowing(context: Context) {
        runCatching { File(context.filesDir, FOLLOW_FILE).delete() }
        FollowSession.clear()
        WarmRhythm.stop()
        Handover.advise(context, BridgeEvent.HubAdvice("none", "", ""))
        flow.update { it.copy(follow = FollowState.Idle) }
        send(BridgeWire.followStop())
    }

    /** The phone this phone shows, or null while it shows its own HQ. A damaged file counts as none. */
    fun followTarget(context: Context): String? = runCatching {
        File(context.filesDir, FOLLOW_FILE).takeIf { it.isFile && it.length() <= FOLLOW_ID_CHARS + 2 }?.readText()?.trim()?.lowercase()
    }.getOrNull()?.takeIf(::isDeviceId)

    /** A device id as `hq bridge peers` lists it: 64 hex digits, so it can never become anything else on a command line. */
    internal fun isDeviceId(text: String): Boolean = text.length == FOLLOW_ID_CHARS && text.all { it in '0'..'9' || it in 'a'..'f' || it in 'A'..'F' }

    /** Receives model access from someone the person trusts. The key that comes back is sealed in [handle]. */
    fun receiveGift(link: String): Boolean {
        flow.update { it.copy(gift = GiftState.Connecting) }
        val sent = send(BridgeWire.provisionReceive(link))
        if (!sent) flow.update { it.copy(gift = GiftState.Failed(GiftFailure.Stopped, BridgeReducer.BRIDGE_STOPPED)) }
        return sent
    }
    fun forgetGift() = flow.update(BridgeReducer::resetGift)

    /** The sign-in command, held until the bridge has started: it is sent the moment `ready` arrives. */
    @Volatile private var pendingCopilot: String? = null

    /**
     * Connects a Copilot seat: asks hq for a GitHub code, shows it, and seals the token that comes back in [handle]. [host] is
     * the `name.ghe.com` address of an organization on GitHub Enterprise Cloud, or null for github.com. The bridge is started
     * if it is not running, and goes off again when [stopUnlessEnabled] is called.
     */
    fun startCopilot(context: Context, host: String?) {
        flow.update { it.copy(copilot = CopilotState.Starting) }
        val line = BridgeWire.copilotSignin(host)
        startForPairing(context)
        if (state.value.running && send(line)) return
        pendingCopilot = line
    }

    /** Stops waiting for GitHub. A token that is already being sealed is not undone. */
    fun cancelCopilot() {
        pendingCopilot = null
        if (state.value.copilot !is CopilotState.Saving) send(BridgeWire.copilotCancel())
        flow.update(BridgeReducer::resetCopilot)
    }

    fun forgetCopilot() = flow.update(BridgeReducer::resetCopilot)

    /** A sign-in that ended on this side, without the bridge: the screen shows it like one the bridge reported. */
    fun copilotFailed(message: String, next: String) = flow.update { it.copy(copilot = CopilotState.Failed("other", message, next)) }
    /** A gift that ended on this side, before or without the bridge: the screen shows it like one the bridge reported. */
    fun giftFailed(reason: GiftFailure) = flow.update { it.copy(gift = GiftState.Failed(reason, "")) }
    fun forgetTicketEnd() = flow.update { it.copy(ticketEnd = null, ticketShow = null) }
    fun dismissLine() = flow.update { it.copy(line = null, lineIsError = false) }

    private fun supervise(context: Context, gen: Int) {
        var backoff = BACKOFF_MIN_MS
        while (gen == generation.get()) {
            val began = System.currentTimeMillis()
            runOnce(context, gen)
            if (gen != generation.get()) return
            val ran = System.currentTimeMillis() - began
            if (restartAsked) {
                restartAsked = false
                backoff = BACKOFF_MIN_MS
                Log.i(TAG, "bridge ended for a new setting, starting again now")
                continue
            }
            backoff = nextBackoff(ran, backoff)
            Log.w(TAG, "bridge ended after ${ran / 1000} s, starting again in ${backoff / 1000} s")
            try { Thread.sleep(backoff) } catch (e: InterruptedException) { return }
        }
    }

    /** How long to wait after a run that ended by itself: the shortest wait after a long run, otherwise twice the last one. */
    internal fun nextBackoff(ranMs: Long, last: Long): Long = if (ranMs >= STABLE_RUN_MS) BACKOFF_MIN_MS else minOf(last * 2, BACKOFF_MAX_MS)

    private fun runOnce(context: Context, gen: Int) {
        val child = try { launch(context) } catch (e: Exception) {
            Log.e(TAG, "could not start the bridge: ${e.javaClass.simpleName}")
            return
        }
        // Stopped while it was starting: this run is not wanted, and must not take the handle of the one that is.
        val wanted = synchronized(lock) {
            (gen == generation.get()).also { if (it) process = child }
        }
        if (!wanted) {
            endChild(child)
            return
        }
        val net = NetworkWatcher(context) {
            Log.i(TAG, if (watchNetwork) "network changed, telling the bridge" else "network changed, not telling the bridge (measurement)")
            if (watchNetwork) networkChanged()
        }
        val power = PowerWatcher(context)
        try {
            net.start()
            power.start()
            readBridgeLines(child.inputStream, { gen == generation.get() }) { line ->
                handle(context, line)
            }
        } finally {
            net.stop()
            power.stop()
            if (process === child) process = null
            // A run that was stopped on purpose must not mark a newer run as stopped.
            if (gen == generation.get()) flow.update(BridgeReducer::stopped)
            endChild(child)
        }
    }

    internal fun readBridgeLines(input: InputStream, isCurrent: () -> Boolean, handleLine: (String) -> Boolean) {
        try {
            input.bufferedReader(Charsets.UTF_8).use { reader ->
                while (isCurrent()) {
                    val line = reader.readLine() ?: break
                    // A line read just as the run was stopped belongs to a run nobody is looking at.
                    if (!isCurrent() || handleLine(line)) break
                }
            }
        } catch (e: IOException) {
            // A restart can close the pipe mid-read, so let the supervisor clean up and retry.
            Log.w(TAG, e.javaClass.simpleName)
        }
    }

    /** A pairing that succeeded is what turns "Paired devices" on for good. */
    private fun rememberPairing(context: Context) {
        synchronized(lock) {
            remember(context, true)
            temporary = false
        }
    }

    /** Returns true after `bye`: nothing the child still says is true. */
    private fun handle(context: Context, line: String): Boolean {
        val event = BridgeWire.parse(line) ?: return false
        // Names of events only: a ticket's link holds the one-time code and the digits are secret to the person.
        Log.i(TAG, "bridge: ${event.javaClass.simpleName}")
        flow.update { BridgeReducer.reduce(it, event, System.currentTimeMillis()) }
        PairRequestNotice.on(context, event)
        if (event is BridgeEvent.ProvisionGiven) sealGift(context, event)
        if (event is BridgeEvent.CopilotGiven) sealCopilot(context, event)
        // hq reads the sealed token when it starts, so it starts again once the model is written.
        if (event is BridgeEvent.CopilotDone) HubService.restartHq()
        // The edge's relay is how the edge finds this phone, and the child reads its relay only when it starts.
        if (event is BridgeEvent.EdgeRegistered) setRelay(context, event.relay)
        if (event is BridgeEvent.EdgeForgotten && event.changed) setRelay(context, null)
        // HQ reads the connector settings when it starts.
        if (event is BridgeEvent.ConnectorEnabled || event is BridgeEvent.ConnectorDisabled) HubService.restartHq()
        if (event is BridgeEvent.FollowGiven) {
            FollowSession.set(event.port, event.token)
            // A copy of that HQ is kept while it is shown, so this phone can take over with what it has seen.
            WarmRhythm.start(context) { fresh -> send(BridgeWire.warmPull(fresh)) }
        }
        if (event is BridgeEvent.HandoverAsked) Handover.respond(context)
        if (event is BridgeEvent.HubMoved) Handover.stepAside(context, event.peer, event.term)
        if (event is BridgeEvent.HubAdvice) Handover.advise(context, event)
        if (event is BridgeEvent.FollowStopped) {
            FollowSession.clear()
            WarmRhythm.stop()
        }
        // HQ reads the list of phones that may show it, and the bridge offers it, only when they start.
        if (event is BridgeEvent.FollowAllowed && event.restart) {
            HubService.restartHq()
            restartBridge()
        }
        // Only the bridge offers the copy, so only the bridge starts again (HQ keeps running).
        if (event is BridgeEvent.StandbyAllowed && event.restart) restartBridge()
        // Only the bridge offers the facts, so only the bridge starts again (HQ keeps running).
        if (event is BridgeEvent.FactsAllowed && event.restart) restartBridge()
        if (event is BridgeEvent.AppsAllowed && event.restart) restartBridge()
        if (event is BridgeEvent.HotspotAllowed && event.restart) restartBridge()
        // The bridge reads which relays to stay on when it starts.
        if (event is BridgeEvent.EdgeAdded) restartBridge()
        // Only the bridge serves the website.
        if (event is BridgeEvent.Site && event.restart) restartBridge()
        if (event is BridgeEvent.Ready) {
            followTarget(context)?.let { id ->
                flow.update { it.copy(follow = FollowState.Asking(id)) }
                send(BridgeWire.followRequest(id))
            }
            refreshPeers()
            refreshEdge()
            refreshConnector()
            refreshSite()
            pendingCopilot?.let { line -> pendingCopilot = null; send(line) }
        }
        if (event is BridgeEvent.Joined || (event is BridgeEvent.Decision && event.result == "paired")) {
            rememberPairing(context)
            refreshPeers()
        }
        // The other phone is adding this one: it lists this phone when its HQ starts again, so ask for a while.
        if (event is BridgeEvent.Joined && event.show) startFollowing(context, event.id, FOLLOW_WAIT_SECS)
        // The host can see the device on its list a moment after it answered "too late"; the end of the ticket knows.
        if (event is BridgeEvent.TicketClosed && event.paired) rememberPairing(context)
        return event is BridgeEvent.Bye
    }

    /**
     * Seals a key someone gave this phone, as a typed key is sealed, then tells `hq` so it keeps the giver's model.
     * Only the names hq reads for the three providers it can be given, and never over a key already stored.
     */
    private fun sealGift(context: Context, gift: BridgeEvent.ProvisionGiven) {
        val failure = when {
            gift.credential !in GiftCredentials.NAMES -> GiftFailure.Other
            KeyVault.hasModelKey(context) -> GiftFailure.Keyed
            KeyVault.put(context, gift.credential, gift.key) != null -> GiftFailure.NotSaved
            else -> null
        }
        if (failure == null) send(BridgeWire.provisionSaved())
        else giftFailed(failure)
    }

    /**
     * Seals the Copilot token the account signed in with, as a typed key is sealed, then tells `hq` so it writes the model.
     * Only the one name hq reads for Copilot.
     */
    private fun sealCopilot(context: Context, given: BridgeEvent.CopilotGiven) {
        val refused = given.credential != CopilotCredentials.NAME || KeyVault.put(context, given.credential, given.token) != null
        if (refused) copilotFailed(CopilotCredentials.NOT_SEALED, CopilotCredentials.NOT_SEALED_NEXT)
        else send(BridgeWire.copilotSaved())
    }

    private fun launch(context: Context): Process {
        val lib = example.hq.spike.engine.HqBinary.current(context)
        val home = File(context.filesDir, "hqhome").apply { mkdirs() }
        val relay = relay(context)
        // With a relay, a ticket needs no addresses: the code is much smaller and shows no IP address.
        val cmd = listOf(lib.path, "bridge", "run", "--relay", relay, "--name", deviceName()) + if (relay == "none") emptyList() else listOf("--no-addrs")
        val pb = ProcessBuilder(cmd)
        // No credentials: the bridge needs the vault database and its own key, nothing else.
        pb.environment().apply {
            clear()
            put("HOME", home.path)
            put("TMPDIR", context.cacheDir.path)
            put("HQ_PROFILE", "mobile")
            put("HQ_VAULT_PATH", File(home, ".vault").path)
            put("HQ_CONFIG_PATH", File(home, "config.yaml").path)
            // The sign-in this phone gives a phone the owner let show its HQ (`bridge.followers`); nothing is offered without it.
            runCatching { HubService.token(context) }.getOrNull()?.takeIf { it.isNotBlank() }?.let { put("HQ_WEB_AUTH_TOKEN", it) }
            // What a bionic executable looks for at start.
            System.getenv("ANDROID_ROOT")?.let { put("ANDROID_ROOT", it) }
            System.getenv("ANDROID_DATA")?.let { put("ANDROID_DATA", it) }
        }
        pb.redirectError(ProcessBuilder.Redirect.appendTo(trimmed(File(context.filesDir, "bridge.log"))))
        return pb.start()
    }

    /** The relay to use, from files/bridge_relay: "default" (n0's public relays, the default, so a phone is found again after a network change), "none" (direct only) or the owner's own relay URL. */
    internal fun relay(context: Context): String {
        val text = runCatching { File(context.filesDir, RELAY_FILE).takeIf { it.isFile && it.length() < MAX_RELAY_FILE_BYTES }?.readText()?.trim() }.getOrNull()
        return relayOrDefault(text)
    }

    /** Only the three forms `hq` takes, so a stray line in the file can never become a command-line flag. */
    internal fun relayOrDefault(text: String?): String = text?.takeIf { it == "none" || it == "default" || validRelay(it) } ?: DEFAULT_RELAY

    /** An https address with a host and no spaces. */
    internal fun validRelay(text: String): Boolean =
        text.length < MAX_RELAY_FILE_BYTES && text.startsWith("https://") && text.none(Char::isWhitespace) &&
            runCatching { java.net.URI(text).host }.getOrNull()?.isNotEmpty() == true

    /**
     * The relay choice: an https address, "none" for direct only, or null, empty or "default" for n0's public relays. Returns false for an address it will not keep.
     * A running bridge is ended so the supervisor starts it again with the new choice.
     */
    fun setRelay(context: Context, value: String?): Boolean {
        val file = File(context.filesDir, RELAY_FILE)
        val text = value?.trim().orEmpty()
        if (text.isEmpty() || text == DEFAULT_RELAY) {
            file.delete()
        } else {
            if (text != "none" && !validRelay(text)) return false
            if (runCatching { file.writeText(text) }.isFailure) return false
        }
        restartBridge()
        return true
    }

    private const val MAX_RELAY_FILE_BYTES = 512L

    private fun deviceName(): String = Build.MODEL.filter { it.isLetterOrDigit() || it == ' ' || it == '-' }.trim().take(NAME_MAX_CHARS).ifEmpty { "Android phone" }

    private fun trimmed(log: File): File {
        if (log.length() > MAX_LOG_BYTES) log.delete()
        return log
    }

    private fun endChild(child: Process) {
        runCatching { child.outputStream.write((BridgeWire.quit() + "\n").toByteArray()); child.outputStream.flush() }
        runCatching { child.outputStream.close() }
        if (!child.waitFor(QUIT_WAIT_MS, TimeUnit.MILLISECONDS)) child.destroyForcibly()
    }
}
