package example.hq.spike.modes

import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId

/**
 * Modes: a named state that sets several small things on the phone at once (Do Not Disturb, the ringer, media volume).
 * Everything in this file is a pure function of its inputs, so the rules are tested without a phone. The Android calls live in
 * [AndroidSystemModes]; the owner's switch, the HQ is acting notice and the audit come from `PhoneControl` (rung 1).
 */
enum class Mode(val id: String) {
    Normal("normal"), Meeting("meeting"), Focus("focus"), Night("night"), Driving("driving");

    companion object {
        fun of(id: String?): Mode? = entries.firstOrNull { it.id == id }
    }
}

/** Do Not Disturb as the phone reports it. [Silence] is the owner's own "total silence", read and restored but never chosen by a mode. */
enum class Dnd { Off, Priority, Alarms, Silence }

enum class Ringer { Normal, Vibrate, Silent }

/** What the three things are set to. [media] is a volume index on the phone's own scale. */
data class Levels(val dnd: Dnd, val ringer: Ringer, val media: Int)

/** The fields to change; null means leave it alone. */
data class Writes(val dnd: Dnd? = null, val ringer: Ringer? = null, val media: Int? = null) {
    val isEmpty: Boolean get() = dnd == null && ringer == null && media == null
}

/** What one mode asks for. A null field is left as the owner had it. [mediaPct] is 0 to 100 of the media volume range. */
data class Effect(val dnd: Dnd?, val ringer: Ringer?, val mediaPct: Int?)

object ModeEffects {
    /** Normal asks for nothing: it is the owner's own settings, put back. */
    fun of(mode: Mode): Effect = when (mode) {
        Mode.Normal -> Effect(null, null, null)
        Mode.Meeting -> Effect(Dnd.Priority, Ringer.Vibrate, 0)
        Mode.Focus -> Effect(Dnd.Priority, null, null)
        Mode.Night -> Effect(Dnd.Alarms, null, null)
        Mode.Driving -> Effect(Dnd.Priority, Ringer.Normal, 70)
    }
}

object ModeMath {
    /** What the phone should read while [effect] is on, given what the owner had before ([base]). Fields the mode leaves alone stay as the owner had them. */
    fun target(effect: Effect, base: Levels, mediaMax: Int): Levels = Levels(
        dnd = effect.dnd ?: base.dnd,
        ringer = effect.ringer ?: base.ringer,
        media = effect.mediaPct?.let { ((it.coerceIn(0, 100) * mediaMax) + 50) / 100 } ?: base.media,
    )

    /** Only the fields that differ, so a switch between two modes never rewrites what the owner changed by hand. */
    fun writes(from: Levels, to: Levels): Writes = Writes(
        dnd = to.dnd.takeIf { it != from.dnd },
        ringer = to.ringer.takeIf { it != from.ringer },
        media = to.media.takeIf { it != from.media },
    )
}

/** What started a mode: the owner, a calendar event, or the time of day. */
enum class Source { Manual, Calendar, Time }

/**
 * The mode now, what started it, and what the owner had before so it can be put back. [key] names the trigger window (one
 * event, one night) so it is not started twice. [dismissed] holds windows the owner ended by hand or with Stop: they do not start again.
 */
data class ModeState(
    val mode: Mode = Mode.Normal,
    val source: Source? = null,
    val key: String? = null,
    val sinceMs: Long = 0L,
    val before: Levels? = null,
    val dismissed: Set<String> = emptySet(),
)

/** What the owner chose to start by itself. Both are off until switched on. */
data class ModeConfig(
    val calendar: Boolean = false,
    val night: Boolean = false,
    val nightStartMin: Int = 22 * 60,
    val nightEndMin: Int = 6 * 60,
)

/** One calendar instance, cut down to what a mode needs. No title, no place, no people. */
data class Slot(val id: Long, val beginMs: Long, val endMs: Long, val allDay: Boolean)

data class Candidate(val mode: Mode, val source: Source, val key: String)

object ModeTriggers {
    /** An event longer than this is not a meeting (a trip, a day off, a festival). */
    const val MAX_MEETING_MS = 8 * 60 * 60_000L
    private const val MIN_MEETING_MS = 60_000L

    /** Meetings that are on right now. All-day and very long events do not count. */
    fun calendar(slots: List<Slot>, nowMs: Long): List<Candidate> = slots
        .filter { !it.allDay && it.beginMs <= nowMs && nowMs < it.endMs && (it.endMs - it.beginMs) in MIN_MEETING_MS..MAX_MEETING_MS }
        .map { Candidate(Mode.Meeting, Source.Calendar, "cal:${it.id}:${it.beginMs}") }

    /** Night, when the clock is inside the owner's hours. The window may cross midnight; its key is the day it began. */
    fun night(config: ModeConfig, nowMs: Long, zone: ZoneId): Candidate? {
        if (!config.night || config.nightStartMin == config.nightEndMin) return null
        val local = Instant.ofEpochMilli(nowMs).atZone(zone)
        val minute = local.hour * 60 + local.minute
        val s = config.nightStartMin
        val e = config.nightEndMin
        val day: LocalDate = when {
            s < e -> if (minute in s until e) local.toLocalDate() else return null
            minute >= s -> local.toLocalDate()
            minute < e -> local.toLocalDate().minusDays(1)
            else -> return null
        }
        return Candidate(Mode.Night, Source.Time, "time:night:$day")
    }

    fun all(config: ModeConfig, slots: List<Slot>, nowMs: Long, zone: ZoneId): List<Candidate> =
        (if (config.calendar) calendar(slots, nowMs) else emptyList()) + listOfNotNull(night(config, nowMs, zone))
}

/** What the engine wants next: the mode, why, and the trigger windows still dismissed. */
data class Plan(val mode: Mode, val source: Source?, val key: String?, val dismissed: Set<String>)

object ModeEngine {
    /**
     * Decides the mode from what is true now. A mode the owner picked stays until the owner changes it. A mode a trigger started
     * stays while its window is the first open one and ends with it. When two windows overlap the calendar wins (candidates come calendar first), and the clock's mode comes back when the meeting is over.
     * A window the owner dismissed does not start again.
     */
    fun plan(s: ModeState, candidates: List<Candidate>): Plan {
        val live = candidates.map { it.key }.toSet()
        val dismissed = s.dismissed.intersect(live)
        if (s.source == Source.Manual && s.mode != Mode.Normal) return Plan(s.mode, s.source, s.key, dismissed)
        val open = candidates.filter { it.key !in dismissed }
        if (s.source != null && s.source != Source.Manual && s.mode != Mode.Normal && open.firstOrNull()?.key == s.key) {
            return Plan(s.mode, s.source, s.key, dismissed)
        }
        val next = open.firstOrNull() ?: return Plan(Mode.Normal, null, null, dismissed)
        return Plan(next.mode, next.source, next.key, dismissed)
    }

    /** The owner ended the mode by hand or pressed Stop: every window that is on now stays dismissed until it is over. */
    fun dismissAll(s: ModeState, candidates: List<Candidate>): Set<String> =
        s.dismissed + candidates.map { it.key } + listOfNotNull(s.key?.takeIf { s.source != Source.Manual })
}
