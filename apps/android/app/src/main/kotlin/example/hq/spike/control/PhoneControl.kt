package example.hq.spike.control

import android.content.Context
import example.hq.spike.data.HqServices
import java.util.concurrent.atomic.AtomicLong
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import org.json.JSONObject

/** What the device-action handler asks before it runs an action that belongs to a rung. Tests give it a fake. */
interface ControlGate {
    /** A token when the rung is on and the action is a machine name; null means do not act. Every token must be passed to [end]. */
    fun begin(rung: Rung, actionName: String): String?
    fun end(token: String, actionName: String, rung: Rung, outcome: AuditLine.Outcome)

    /** One audit line for something that must happen whether or not the owner's notices are on, such as putting the phone's settings back. */
    fun record(rung: Rung, actionName: String, outcome: AuditLine.Outcome) {}
}

/** What reacts when the owner takes control back: a standing state HQ set, such as a mode, is put back as the owner had it. */
interface ControlListener {
    /** Stop was pressed, from the notice, Settings, or Stop everything. */
    fun onStop(c: Context)

    /** The owner turned [rung] off. */
    fun onRungOff(c: Context, rung: Rung)
}

/**
 * The one door every phone action goes through (docs/security/PHONE_CONTROL.md). It owns the switches, the HQ is acting
 * notice with its Stop, and the audit. A new action module declares its rung and the handler does the rest, so no module
 * builds its own switch, stop or log.
 */
object PhoneControl : ControlGate {
    private val seq = AtomicLong()
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    @Volatile private var lastFlushMs = 0L
    private const val FLUSH_EVERY_MS = 60_000L
    @Volatile private var app: Context? = null
    private val listeners = java.util.concurrent.CopyOnWriteArrayList<ControlListener>()

    /** Registered once at start. Each one is called after the switches have changed, and one failing never stops the next. */
    fun listen(l: ControlListener) { if (l !in listeners) listeners.add(l) }

    /** Called once from the application. Nothing here works before it. */
    fun attach(c: Context) { app = c.applicationContext }

    private fun ctx(): Context = checkNotNull(app) { "PhoneControl.attach was not called" }

    fun state(): ControlState = ControlStore.read(ctx())

    fun enable(rung: Rung, who: Who = Who.Owner) {
        ControlStore.update(ctx()) { ControlCore.enable(it, rung, who, System.currentTimeMillis()) }
        audit(rung, "switch.on", AuditLine.Phase.Finished, AuditLine.Outcome.Ok)
    }

    fun disable(rung: Rung) {
        val c = ctx()
        val before = ControlStore.read(c)
        ControlStore.update(c) { ControlCore.disable(it, rung) }
        ControlChip.sync(c, ControlStore.read(c))
        if (rung in before.on) audit(rung, "switch.off", AuditLine.Phase.Finished, AuditLine.Outcome.Ok)
        listeners.forEach { runCatching { it.onRungOff(c, rung) } }
    }

    override fun record(rung: Rung, actionName: String, outcome: AuditLine.Outcome) =
        audit(rung, actionName, AuditLine.Phase.Finished, outcome)

    override fun begin(rung: Rung, actionName: String): String? {
        val c = ctx()
        // No visible notice, no action: if the owner has blocked this app's notices, HQ must not drive the phone unseen.
        if (!ControlChip.canShow(c)) {
            audit(rung, actionName, AuditLine.Phase.Asked, AuditLine.Outcome.Denied)
            return null
        }
        val token = "$actionName.${seq.incrementAndGet()}"
        var started = false
        val next = ControlStore.update(c) { s -> ControlCore.begin(s, rung, token, System.currentTimeMillis())?.also { started = true } ?: s }
        if (!started) {
            audit(rung, actionName, AuditLine.Phase.Asked, AuditLine.Outcome.Denied)
            return null
        }
        audit(rung, actionName, AuditLine.Phase.Started, AuditLine.Outcome.None)
        ControlChip.sync(c, next)
        return token
    }

    override fun end(token: String, actionName: String, rung: Rung, outcome: AuditLine.Outcome) {
        val c = ctx()
        val next = ControlStore.update(c) { ControlCore.end(it, token) }
        audit(rung, actionName, AuditLine.Phase.Finished, outcome)
        ControlChip.sync(c, next)
    }

    /**
     * The owner pressed Stop, on the notice, in Settings, or Stop everything from the app. It works with the screen on or off:
     * every action ends, every rung goes off, and the notice goes.
     */
    fun stop(c: Context = ctx()) {
        val before = ControlStore.read(c)
        val next = ControlStore.update(c) { ControlCore.stop(it) }
        ControlChip.sync(c, next)
        before.acting.values.toSet().ifEmpty { setOf(Rung.Shell) }.forEach { audit(it, "stop", AuditLine.Phase.Stopped, AuditLine.Outcome.Ok, c) }
        listeners.forEach { runCatching { it.onStop(c) } }
    }

    /**
     * The Stop floating over the app HQ is working in: HQ's control of this phone's screen ends and it asks again next time.
     * The screen service refuses HQ meanwhile, whether or not this reaches HQ. Screen control itself stays on.
     */
    fun screenStopped(c: Context = ctx()) {
        audit(Rung.Operator, "stop", AuditLine.Phase.Stopped, AuditLine.Outcome.Ok, c)
        scope.launch { runCatching { HqServices.get(c.applicationContext).client.postJson("/api/screen/this-phone/stop", JSONObject()) } }
    }

    /** The screen went off: rung 3 does not outlive it. */
    fun screenOff(c: Context = ctx()) {
        val before = ControlStore.read(c)
        if (before.on.keys.none { it.endsWithScreen } && !before.isActing) return
        val next = ControlStore.update(c) { ControlCore.screenOff(it) }
        ControlChip.sync(c, next)
    }

    private fun audit(rung: Rung, action: String, phase: AuditLine.Phase, outcome: AuditLine.Outcome, c: Context = ctx()) {
        ControlAuditFile.append(c, AuditLine(System.currentTimeMillis(), rung, action, phase, outcome))
        flushSoon(c, force = phase == AuditLine.Phase.Stopped)
    }

    /** Sends the queue to the vault at most once a minute, or at once after a Stop. A failure leaves the lines queued for the next try. */
    private fun flushSoon(c: Context, force: Boolean) {
        val now = System.currentTimeMillis()
        if (!force && now - lastFlushMs < FLUSH_EVERY_MS) return
        lastFlushMs = now
        scope.launch { runCatching { ControlAuditFile.flush(c, HqServices.get(c.applicationContext).background) } }
    }
}
