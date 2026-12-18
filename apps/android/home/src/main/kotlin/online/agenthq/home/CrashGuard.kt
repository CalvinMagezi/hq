package online.agenthq.home

import java.io.File

private const val CRASH_LIMIT = 3

internal class CrashGuard(
    private val file: File,
    private val clock: () -> Long = System::currentTimeMillis,
) {
    @Synchronized
    fun recordCrash() {
        val now = clock()
        val recorded = (recentCrashes(now) + now).sorted().takeLast(CRASH_LIMIT)
        runCatching { writeAtomically(file, recorded.joinToString("\n")) }
    }

    @Synchronized
    fun needsRecovery(): Boolean = recentCrashes(clock()).size >= CRASH_LIMIT

    private fun recentCrashes(now: Long): List<Long> = runCatching {
        file.readLines().mapNotNull(String::toLongOrNull).filter { it in (now - TEN_MINUTES_MS)..now }
    }.getOrDefault(emptyList())
}
