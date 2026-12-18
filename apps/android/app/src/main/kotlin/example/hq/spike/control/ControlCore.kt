package example.hq.spike.control

/**
 * The control ladder (docs/security/PHONE_CONTROL.md). Rung 0, opening things and handing off, needs no switch. Each rung
 * here has its own switch, off until the owner turns it on. Rungs 3 and 4 turn themselves off after 15 minutes and when the
 * screen goes off, so a forgotten switch never stays live.
 */
/** How long rungs 3 and 4 stay on: fifteen minutes. */
const val AUTO_OFF_MS = 15 * 60_000L

enum class Rung(val number: Int, val autoOffMs: Long?) {
    /** Modes, notices and small switches. */
    Switches(1, null),
    /** Home control through the HQ launcher. */
    Home(2, null),
    /** Shell reach from the Mac over adb. */
    Shell(3, AUTO_OFF_MS),
    /** Operator mode. Nothing is built on it yet. */
    Operator(4, AUTO_OFF_MS);

    companion object {
        fun of(number: Int): Rung? = entries.firstOrNull { it.number == number }
    }
}

/** Who turned a rung on: the owner on this phone, or the Mac through an adb grant the owner started. */
enum class Who { Owner, Mac }

/** One rung that is on. [expiresAtMs] is set for the rungs that turn themselves off. */
data class Grant(val who: Who, val sinceMs: Long, val expiresAtMs: Long?)

/**
 * What the phone lets HQ do right now. [acting] is the actions HQ is driving at this moment (id to rung), which is what the
 * HQ is acting chip counts. [stopRequested] is true from a Stop until the owner turns a rung on again, so the launcher can
 * clear its chip.
 */
data class ControlState(
    val on: Map<Rung, Grant> = emptyMap(),
    val acting: Map<String, Rung> = emptyMap(),
    val stopRequested: Boolean = false,
) {
    val isActing: Boolean get() = acting.isNotEmpty()

    /** The highest rung with an action running, for the chip's words. */
    val actingRung: Rung? get() = acting.values.maxByOrNull { it.number }

    /** The soonest moment a rung turns itself off, or null when none will. */
    val expiresAtMs: Long? get() = on.values.mapNotNull { it.expiresAtMs }.minOrNull()
}

/**
 * The rules, as pure functions of the state and a clock so they are tested without a phone. A store keeps the state; nothing
 * here touches Android.
 */
object ControlCore {
    /** Action ids are short machine names (`adb.grant`, `mode.set`), never a sentence. This is what keeps free text out of the audit. */
    private val ACTION_ID = Regex("^[a-z][a-z0-9_.]{0,47}$")

    /** Whether [id] may name an action in the chip and the audit. */
    fun validActionId(id: String): Boolean = ACTION_ID.matches(id)

    fun enable(s: ControlState, rung: Rung, who: Who, now: Long): ControlState =
        s.copy(on = s.on + (rung to Grant(who, now, rung.autoOffMs?.let { now + it })), stopRequested = false)

    fun disable(s: ControlState, rung: Rung): ControlState =
        s.copy(on = s.on - rung, acting = s.acting.filterValues { it != rung })

    /** Turns off every rung whose time is up, and ends the actions that were running under it. */
    fun sweep(s: ControlState, now: Long): ControlState {
        val over = s.on.filterValues { g -> g.expiresAtMs?.let { it <= now } == true }.keys
        return over.fold(s) { acc, rung -> disable(acc, rung) }
    }

    /** The screen went off: rungs 3 and 4 do not outlive it. */
    fun screenOff(s: ControlState): ControlState =
        Rung.entries.filter { it.autoOffMs != null }.fold(s) { acc, rung -> disable(acc, rung) }

    fun allows(s: ControlState, rung: Rung, now: Long): Boolean {
        val g = s.on[rung] ?: return false
        return g.expiresAtMs?.let { it > now } ?: true
    }

    /** Starts an action under [rung]. Null when the rung is off or the id is not a machine name, so the caller must not act. */
    fun begin(s: ControlState, rung: Rung, actionId: String, now: Long): ControlState? =
        if (validActionId(actionId) && allows(s, rung, now)) s.copy(acting = s.acting + (actionId to rung)) else null

    fun end(s: ControlState, actionId: String): ControlState = s.copy(acting = s.acting - actionId)

    /** Stop: every action ends and every rung goes off, like Stop everything takes back every grant. The owner turns back on what they want. */
    fun stop(s: ControlState): ControlState = s.copy(on = emptyMap(), acting = emptyMap(), stopRequested = true)
}
