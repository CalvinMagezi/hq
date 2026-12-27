package online.agenthq.home

import java.io.File

/** How long the launcher keeps showing what HQ last said while it cannot be reached. */
internal const val HELD_MAX_MS = 24 * 60 * 60 * 1000L
private const val MINUTE_MS = 60_000L

/** How long home shows held facts without saying HQ is away: the time HQ is given to answer after the phone is picked up. */
internal const val GRACE_MS = 8_000L

internal enum class HqPhase {
    /** No HQ on this phone, or none this launcher may read: HQ parts are not drawn. */
    Absent,

    /** HQ is here but has not said anything yet. */
    Connecting,

    Live,

    /** HQ is restarting, updating or unreachable, and [HqFeed.state] is what it said before. */
    Reconnecting,
}

/**
 * [ageMinutes] is how old held facts are, so the note on screen moves on as the wait does. [quiet] is a wait too short to
 * mention yet: the held facts are drawn as they are.
 */
internal data class HqFeed(val phase: HqPhase = HqPhase.Absent, val state: HqState? = null, val ageMinutes: Long = 0, val quiet: Boolean = false)

/** Keeps a wait of [waitedMs] to itself while it is short. */
internal fun HqFeed.settled(waitedMs: Long): HqFeed = if (phase == HqPhase.Reconnecting && waitedMs < GRACE_MS) copy(quiet = true) else this

/**
 * What the home screen should show. [read] is what HQ answered just now, null when it did not. [last] is the
 * newest answer that was live.
 */
internal fun hqFeed(installed: Boolean, read: HqState?, last: HqState?, now: Long): HqFeed {
    if (!installed) return HqFeed()
    if (read != null && read.isLive(now)) return HqFeed(HqPhase.Live, read)
    // With nothing remembered, an answer that already says HQ is down can still carry what it knew before.
    val held = (last ?: read?.takeIf { it.hasFacts })?.takeIf { now - it.updatedAt <= HELD_MAX_MS }
    if (held == null) return HqFeed(HqPhase.Connecting)
    return HqFeed(HqPhase.Reconnecting, held, (now - held.updatedAt).coerceAtLeast(0) / MINUTE_MS)
}

/** The last live answer, kept so a restart of the phone or the launcher still has something to show. */
internal class HqStateCache(filesDir: File) {
    private val file = File(filesDir, FILE)

    fun load(): HqState? = runCatching { HqState.parse(file.readText()) }.getOrNull()

    @Synchronized
    fun save(json: String): Boolean = runCatching { writeAtomically(file, json, durable = false) }.isSuccess

    @Synchronized
    fun clear() {
        runCatching { file.delete() }
    }

    companion object {
        const val FILE = "home-hq-state.json"
    }
}
