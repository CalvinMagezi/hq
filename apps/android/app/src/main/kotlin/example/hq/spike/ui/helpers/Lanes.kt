package example.hq.spike.ui.helpers

import example.hq.spike.data.HqClient.HelperRow
import example.hq.spike.data.LaneReading
import example.hq.spike.data.LaneReport
import example.hq.spike.data.LaneWindow
import java.time.Instant
import java.time.format.DateTimeParseException

/** How a lane's allowance reads: the server's own flags, never a threshold worked out here. */
enum class LaneTone { Ok, Warn, Danger, Unknown }

/** One lane's row as facts; the screen turns them into the catalogue's sentences. */
data class LaneLine(
    /** The lane as the server names it (`claude`, `codex`, `copilot`, `opencode`, or a profile). */
    val lane: String,
    val tone: LaneTone,
    /** Share still left of the tightest window, 0 to 100. Null when the allowance cannot be read. */
    val leftPercent: Int?,
    val window: String?,
    val resetsInSeconds: Long?,
    /** Set when the reading is a projection past the pace line and no flag has fired yet. */
    val headingForPercent: Int?,
    /** Seconds since the reading, only when it is old. */
    val oldSeconds: Long?,
    /** Why the allowance cannot be read, in the server's words. */
    val reason: String?,
    val running: Int,
    val needs: Int,
)

/** What to do next, in the order it matters. */
sealed interface LaneNext {
    data class Needs(val count: Int) : LaneNext
    data class Low(val lanes: List<String>) : LaneNext
    data object Clear : LaneNext
}

data class LaneBoard(val lines: List<LaneLine>, val quiet: List<String>, val next: LaneNext?) {
    /** True when there are lanes to show and not one of their allowances could be read. */
    val noneRead: Boolean get() = lines.isNotEmpty() && lines.all { it.leftPercent == null }
}

/** The lane list on the Helpers place, the phone's twin of the web's `lib/lanes.ts`. Pure: facts in, facts out. */
object Lanes {
    /** The lane a helper's kind draws on, as the server maps it (`lane_gate::lane_of_kind`); a profile is its own lane. */
    fun laneOf(harness: String): String = when (harness) {
        "claude-code" -> "claude"
        "github-copilot", "copilot-cli" -> "copilot"
        "antigravity" -> "agy"
        else -> harness
    }

    private fun tightest(r: LaneReading): LaneWindow? =
        r.windows.filter { !it.expired && it.usedPercent != null }.maxByOrNull { it.usedPercent ?: 0.0 }

    /** Of one lane's readings (one per computer and account), the one that says the most. */
    private fun pick(readings: List<LaneReading>): LaneReading? {
        val known = readings.filter { it.confidence != "unknown" && tightest(it) != null }
        return (known.ifEmpty { readings }).maxByOrNull { tightest(it)?.usedPercent ?: 0.0 }
    }

    private fun secondsUntil(iso: String?, now: Instant): Long? = iso?.let {
        try { maxOf(0L, Instant.parse(it).epochSecond - now.epochSecond) } catch (e: DateTimeParseException) { null }
    }

    private fun describe(lane: String, r: LaneReading?, now: Instant, running: Int, needs: Int): LaneLine {
        val w = r?.let { tightest(it) }
        if (r == null || w == null) return LaneLine(lane, LaneTone.Unknown, null, null, null, null, null, r?.reason, running, needs)
        val tone = when {
            w.block -> LaneTone.Danger
            w.warn || w.overPaceProjected != null -> LaneTone.Warn
            else -> LaneTone.Ok
        }
        val heading = if (!w.block && !w.warn) w.overPaceProjected?.let { Math.round(it).toInt() } else null
        return LaneLine(
            lane = lane, tone = tone,
            leftPercent = Math.round(100.0 - (w.usedPercent ?: 0.0)).toInt().coerceAtLeast(0),
            window = w.label, resetsInSeconds = secondsUntil(w.resetsAt, now), headingForPercent = heading,
            oldSeconds = if (r.confidence == "stale") r.ageSeconds else null, reason = null, running = running, needs = needs,
        )
    }

    /**
     * The allowance behind one helper, as the line its lane gets on the Helpers place. Nothing running is counted: the ring round a
     * helper shows the lane's room, not its load. A lane that cannot be read comes back as [LaneTone.Unknown], never as empty.
     */
    fun lineFor(report: LaneReport?, harness: String, now: Instant = Instant.now()): LaneLine {
        val lane = laneOf(harness)
        val readings = if (report?.enabled == true) report.lanes.filter { it.lane == lane } else emptyList()
        return describe(lane, pick(readings), now, 0, 0)
    }

    private fun rank(l: LaneLine) = when {
        l.needs > 0 -> 0
        l.tone == LaneTone.Danger -> 1
        l.running > 0 -> 2
        l.tone == LaneTone.Warn -> 3
        l.tone == LaneTone.Ok -> 4
        else -> 5
    }

    /**
     * One row per lane that has a reading or a helper on it. A lane with nothing running and no readable allowance is not a row,
     * only a name in `quiet`, so agents HQ cannot meter do not bury the ones that matter.
     */
    fun board(report: LaneReport?, rows: List<HelperRow>, now: Instant = Instant.now()): LaneBoard {
        val readings = (if (report?.enabled == true) report.lanes else emptyList()).groupBy { it.lane }
        val counts = HashMap<String, IntArray>()
        for (r in rows) {
            if (r.archived || r.status != "running" || !r.reachable) continue
            val c = counts.getOrPut(laneOf(r.harness)) { IntArray(2) }
            c[0] += 1
            if (r.alive != false && r.agentStatus == "blocked") c[1] += 1
        }
        val lines = ArrayList<LaneLine>()
        val quiet = ArrayList<String>()
        for (lane in (readings.keys + counts.keys).toSortedSet()) {
            val c = counts[lane] ?: IntArray(2)
            val line = describe(lane, pick(readings[lane].orEmpty()), now, c[0], c[1])
            if (line.tone == LaneTone.Unknown && line.running == 0) quiet += lane else lines += line
        }
        val sorted = lines.sortedWith(compareBy({ rank(it) }, { it.lane }))
        val needs = sorted.sumOf { it.needs }
        val low = sorted.filter { it.tone == LaneTone.Danger }.map { it.lane }
        val next = when {
            needs > 0 -> LaneNext.Needs(needs)
            low.isNotEmpty() -> LaneNext.Low(low)
            sorted.any { it.running > 0 } -> LaneNext.Clear
            else -> null
        }
        return LaneBoard(sorted, quiet, next)
    }
}
