package example.hq.spike.modes

import example.hq.spike.control.AuditLine
import example.hq.spike.control.ControlGate
import example.hq.spike.control.Rung
import java.time.ZoneId

/** Where the mode and the owner's choices are kept. */
interface ModeFiles {
    fun state(): ModeState
    fun save(s: ModeState)
    fun config(): ModeConfig
}

/** The phone's own settings behind a seam, so the rules run on the JVM against a fake. */
interface SystemModes {
    /** Whether the owner has given this app Do Not Disturb access. Without it a mode cannot start. */
    fun hasAccess(): Boolean
    fun read(): Levels
    fun mediaMax(): Int
    /** May throw; the controller turns that into a failed outcome and puts back what it can. */
    fun write(w: Writes)
}

enum class SetResult { Done, NoAccess, Refused, Failed }

/**
 * Starts and ends modes. Every start goes through the control door (rung 1: the owner's switch, the HQ is acting notice, the
 * audit). Ending never does: a mode must always be put back, even with the switch off or the notices blocked, so a refusal
 * cannot leave the phone stuck in Do Not Disturb.
 */
class ModeController(
    private val files: ModeFiles,
    private val system: SystemModes,
    private val gate: ControlGate,
    private val clock: () -> Long = System::currentTimeMillis,
) {
    private var lastRefused: Triple<String, SetResult, Long>? = null

    @Synchronized fun state(): ModeState = files.state()

    /** The owner picked a mode. Normal ends whatever is on and keeps any window that is on now from starting again. */
    @Synchronized fun choose(mode: Mode, live: List<Candidate> = emptyList()): SetResult {
        if (mode == Mode.Normal) {
            val s = files.state()
            if (s.mode != Mode.Normal) end(s, dismiss = ModeEngine.dismissAll(s, live), action = "mode.end")
            else files.save(s.copy(dismissed = ModeEngine.dismissAll(s, live)))
            return SetResult.Done
        }
        return enter(mode, Source.Manual, "manual:${mode.id}")
    }

    /**
     * One look at the clock and the calendar. [switchOn] is the owner's rung 1 switch; when it is off everything is put back.
     * [slots] is read only when the owner turned calendar starts on.
     */
    @Synchronized fun tick(switchOn: Boolean, config: ModeConfig, slots: () -> List<Slot>, zone: ZoneId): ModeState {
        val s = files.state()
        if (!switchOn) {
            if (s.mode != Mode.Normal) end(s, dismiss = s.dismissed, action = "mode.end")
            return files.state()
        }
        if (s.mode == Mode.Normal && !config.calendar && !config.night) return s
        val now = clock()
        val cands = ModeTriggers.all(config, if (config.calendar) slots() else emptyList(), now, zone)
        val plan = ModeEngine.plan(s, cands)
        if (plan.dismissed != s.dismissed) files.save(files.state().copy(dismissed = plan.dismissed))
        val cur = files.state()
        when {
            plan.mode == cur.mode && plan.key == cur.key -> Unit
            plan.mode == Mode.Normal -> end(cur, dismiss = plan.dismissed, action = "mode.end")
            tooSoonToRetry(plan.key, now) -> Unit
            else -> {
                val r = enter(plan.mode, plan.source!!, plan.key!!)
                if (r == SetResult.NoAccess || r == SetResult.Refused) lastRefused = Triple(plan.key, r, now)
            }
        }
        return files.state()
    }

    /** Stop, or the switch turning off: put everything back, and keep the windows that are on from starting again. */
    @Synchronized fun release(live: List<Candidate> = emptyList()) {
        val s = files.state()
        if (s.mode != Mode.Normal) end(s, dismiss = ModeEngine.dismissAll(s, live), action = "mode.end")
        else if (live.isNotEmpty()) files.save(s.copy(dismissed = ModeEngine.dismissAll(s, live)))
    }

    private fun tooSoonToRetry(key: String?, now: Long): Boolean {
        val r = lastRefused ?: return false
        if (r.first != key) return false
        return when (r.second) {
            SetResult.NoAccess -> !system.hasAccess()
            SetResult.Refused -> now - r.third < RETRY_MS
            else -> false
        }
    }

    private fun enter(mode: Mode, source: Source, key: String): SetResult {
        if (!system.hasAccess()) return SetResult.NoAccess
        val token = gate.begin(Rung.Switches, ACTION_SET) ?: return SetResult.Refused
        val s = files.state()
        val before = s.before.takeIf { s.mode != Mode.Normal } ?: system.read()
        val max = system.mediaMax()
        val from = if (s.mode != Mode.Normal) ModeMath.target(ModeEffects.of(s.mode), before, max) else before
        val to = ModeMath.target(ModeEffects.of(mode), before, max)
        // Saved before the write: if the write stops halfway, the state still says what to put back.
        files.save(s.copy(mode = mode, source = source, key = key, sinceMs = clock(), before = before))
        return try {
            system.write(ModeMath.writes(from, to))
            gate.end(token, ACTION_SET, Rung.Switches, AuditLine.Outcome.Ok)
            SetResult.Done
        } catch (e: RuntimeException) {
            gate.end(token, ACTION_SET, Rung.Switches, AuditLine.Outcome.Failed)
            end(files.state(), dismiss = files.state().dismissed, action = null)
            SetResult.Failed
        }
    }

    private fun end(s: ModeState, dismiss: Set<String>, action: String?) {
        val before = s.before
        var outcome = AuditLine.Outcome.Ok
        if (before != null) {
            val current = ModeMath.target(ModeEffects.of(s.mode), before, system.mediaMax())
            try { system.write(ModeMath.writes(current, before)) } catch (e: RuntimeException) { outcome = AuditLine.Outcome.Failed }
        }
        files.save(ModeState(dismissed = dismiss))
        if (action != null) gate.record(Rung.Switches, action, outcome)
    }

    companion object {
        const val ACTION_SET = "mode.set"
        private const val RETRY_MS = 5 * 60_000L
    }
}
