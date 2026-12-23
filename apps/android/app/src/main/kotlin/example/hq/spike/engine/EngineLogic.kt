package example.hq.spike.engine

/**
 * Which hq runs: the copy inside the app, or the one in the HQ engine package. Pure, so every rule is tested on the JVM.
 *
 * Android never installs a lower build over a higher one, so going back is not an install: the app simply runs its own
 * copy again. That is always safe, because the release rebuilds the app whenever the database schema changes, and an
 * engine is used only when the app is at least as new as the one released with it ([Facts.minApp]).
 */
object EngineLogic {
    /** A run shorter than this that nobody asked to end counts against the engine. */
    const val SHORT_RUN_MS = 60_000L

    /** This many short runs in a row and the app goes back to its own copy. */
    const val SHORT_RUNS = 3

    data class Facts(
        /** The installed engine's build, or null when there is none signed by the app's own key. */
        val engineCode: Long?,
        val appCode: Long,
        /** The oldest app build this engine runs with, from the signed manifest; null when no manifest named it. */
        val minApp: Long?,
        /** The engine build the owner, or repeated crashes, set aside. */
        val setAside: Long,
        /** The engine build that would not start on this phone. */
        val cannotRun: Long,
        /** Builds the signed manifest has pulled. */
        val withdrawn: Set<Long>,
    )

    fun status(f: Facts): EngineStatus {
        val code = f.engineCode ?: return EngineStatus.None
        val minApp = f.minApp ?: return EngineStatus.None
        return when {
            code <= f.appCode || f.appCode < minApp || code in f.withdrawn -> EngineStatus.None
            code == f.cannotRun -> EngineStatus.CannotRun(code)
            code == f.setAside -> EngineStatus.SetAside(code)
            else -> EngineStatus.InUse(code)
        }
    }

    /** The count of short runs in a row after one that lasted [ranMs]; [SHORT_RUNS] means give up on the engine. */
    fun shortRuns(before: Int, ranMs: Long): Int = if (ranMs < SHORT_RUN_MS) before + 1 else 0
}

sealed interface EngineStatus {
    /** No engine newer than the app, so the app's own copy runs. */
    data object None : EngineStatus
    data class InUse(val code: Long) : EngineStatus
    /** Installed but not used, until a newer one arrives or the owner turns it back on. */
    data class SetAside(val code: Long) : EngineStatus
    data class CannotRun(val code: Long) : EngineStatus
}
