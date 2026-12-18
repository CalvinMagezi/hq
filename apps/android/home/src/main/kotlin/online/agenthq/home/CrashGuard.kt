package online.agenthq.home

import java.io.File

private const val CRASH_LIMIT = 3
private const val MAX_MARKER_BYTES = 1024L

internal class CrashGuard(
    private val marker: () -> File?,
    private val clock: () -> Long = System::currentTimeMillis,
) {
    constructor(file: File, clock: () -> Long = System::currentTimeMillis) : this({ file }, clock)

    @Synchronized
    fun recordCrash() {
        val now = clock()
        val recorded = (recentCrashes(now) + now).sorted().takeLast(CRASH_LIMIT)
        runCatching { marker()?.let { writeAtomically(it, recorded.joinToString("\n")) } }
    }

    @Synchronized
    fun needsRecovery(): Boolean = recentCrashes(clock()).size >= CRASH_LIMIT

    private fun recentCrashes(now: Long): List<Long> = runCatching {
        val file = marker() ?: return emptyList()
        // A damaged marker must not require unbounded memory during startup.
        if (file.length() > MAX_MARKER_BYTES) return emptyList()
        file.readLines().mapNotNull(String::toLongOrNull).filter { it in (now - TEN_MINUTES_MS)..now }
    }.getOrDefault(emptyList())
}
