package example.hq.spike

import android.content.Context
import android.os.PowerManager
import android.util.Log
import example.hq.spike.data.HqClient
import example.hq.spike.data.HqServices
import example.hq.spike.data.helpers
import java.util.function.BooleanSupplier
import kotlinx.coroutines.runBlocking

/**
 * Keeps the phone's CPU awake, within a cap, while helpers or edge sessions are doing work that HQ on this phone has to see through
 * (walk-away work, WA8): without it the phone dozes with the screen off, the chat socket and the host link go quiet, and a helper's
 * question waits for the owner to pick the phone up.
 *
 * The rules ([WorkWakeRules]) are plain functions so the cap is tested without a phone. This object only reads the two signals, applies
 * the verdict to one partial wake lock, and waits. Nothing runs while there is no work: the loop sleeps until a frame says helpers or
 * edge sessions moved ([poke]), with a long ceiling in case a frame was missed, so idle cost stays what it was.
 */
object WorkWake {
    private const val TAG = "HQWORKWAKE"
    private const val LOCK_TAG = "hq:work-wake"
    private val signal = Object()
    private var poked = false
    private var lock: PowerManager.WakeLock? = null

    @Volatile private var held = false
    @Volatile private var state = WorkWakeRules.Hold.None

    /** Rung when a frame says helpers or edge sessions changed, so the loop looks now and not at the end of its wait. */
    @JvmStatic fun poke() {
        synchronized(signal) {
            poked = true
            signal.notifyAll()
        }
    }

    /** Runs until [alive] turns false (the service was stopped or started again). Blocking: call it from its own thread. */
    @JvmStatic fun watch(context: Context, alive: BooleanSupplier) {
        val app = context.applicationContext
        try {
            while (alive.asBoolean) {
                val work = WorkWakeRules.look({ WorkWakeRules.Work(helpers = liveHelpers(app), edge = liveEdge(app)) }) {
                    Log.w(TAG, "could not look at the work: ${it.javaClass.simpleName}")
                }
                if (work != null) apply(app, WorkWakeRules.step(state, work, System.currentTimeMillis()))
                // A burst of frames while helpers work rings the loop over and over; one look per gap is enough.
                Thread.sleep(WorkWakeRules.MIN_GAP_MS)
                if (!await(WorkWakeRules.waitMs(held))) break
            }
        } catch (e: InterruptedException) {
            // The service ended.
        } finally {
            release()
        }
    }

    /** Lets go at once (the service is ending). Safe to call twice. */
    @JvmStatic fun release() {
        drop()
        state = WorkWakeRules.Hold.None
    }

    /** Lets go of the lock only: a stretch that ran out its cap keeps its mark, so the next look does not take the lock again. */
    private fun drop() {
        synchronized(signal) {
            val l = lock
            lock = null
            if (l?.isHeld == true) l.release()
            held = false
        }
    }

    private fun apply(app: Context, s: WorkWakeRules.Step) {
        state = s.hold
        when (s.action) {
            WorkWakeRules.Action.Acquire, WorkWakeRules.Action.Renew -> acquire(app)
            WorkWakeRules.Action.Release -> drop()
            WorkWakeRules.Action.None -> Unit
        }
    }

    /** One lock, not reference counted, with a timeout: a process that dies without releasing cannot hold the phone awake past [WorkWakeRules.LEASE_MS]. */
    private fun acquire(app: Context) {
        synchronized(signal) {
            val l = lock ?: app.getSystemService(PowerManager::class.java)?.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, LOCK_TAG)?.apply { setReferenceCounted(false) } ?: return
            lock = l
            l.acquire(WorkWakeRules.LEASE_MS)
            held = true
        }
    }

    /** False when the service ended while waiting. */
    private fun await(ms: Long): Boolean {
        try {
            synchronized(signal) {
                val end = android.os.SystemClock.elapsedRealtime() + ms
                while (!poked) {
                    val left = end - android.os.SystemClock.elapsedRealtime()
                    if (left <= 0) break
                    signal.wait(left)
                }
                poked = false
            }
            return true
        } catch (e: InterruptedException) {
            return false
        }
    }

    private fun liveHelpers(app: Context): Int {
        val rows: List<HqClient.HelperRow> = runBlocking { HqServices.get(app).client.helpers() }
        return WorkWakeRules.liveHelpers(rows)
    }

    private fun liveEdge(app: Context): Int =
        WorkWakeRules.liveEdge(HqServices.get(app).edgeProgress.sessions.value.values.map { it.phase })
}

/** What decides the lock: no Android in here. */
object WorkWakeRules {
    /** One lease. The lock is taken for this long and taken again before it ends while work goes on. */
    const val LEASE_MS = 6L * 60 * 1000

    /** How often a held lock is looked at again: well inside the lease, so a missed look still leaves the phone covered. */
    const val RENEW_MS = 3L * 60 * 1000

    /** The least time between two looks, however many frames ring the loop. */
    const val MIN_GAP_MS = 10_000L

    /** With nothing held the loop waits for a frame; this ceiling is only for a frame that never came. */
    const val IDLE_CEILING_MS = 10L * 60 * 1000

    /** The longest one unbroken stretch of holding. Past it the lock is let go and stays off until the work has all ended and new work starts. */
    const val STRETCH_CAP_MS = 6L * 60 * 60 * 1000

    data class Work(val helpers: Int, val edge: Int) {
        val any: Boolean get() = helpers > 0 || edge > 0
    }

    /** [since] is when the current stretch began; [capped] means this stretch ran out its cap and holds nothing more. */
    data class Hold(val since: Long?, val capped: Boolean) {
        companion object {
            val None = Hold(null, false)
        }
    }

    enum class Action { None, Acquire, Renew, Release }

    data class Step(val hold: Hold, val action: Action)

    /** Null when the work could not be asked for (hq is still starting, say): what is held stays, and the lease ends it anyway. */
    fun look(ask: () -> Work, failed: (Exception) -> Unit): Work? = try {
        ask()
    } catch (e: InterruptedException) {
        throw e
    } catch (e: Exception) {
        // Anything escaping the loop's thread ends the whole app, hq with it.
        failed(e)
        null
    }

    fun step(prev: Hold, work: Work, now: Long): Step = when {
        !work.any -> Step(Hold.None, if (prev.since != null) Action.Release else Action.None)
        prev.capped -> Step(prev, Action.None)
        prev.since == null -> Step(Hold(now, false), Action.Acquire)
        now - prev.since >= STRETCH_CAP_MS -> Step(Hold(prev.since, true), Action.Release)
        else -> Step(prev, Action.Renew)
    }

    fun waitMs(held: Boolean): Long = if (held) RENEW_MS else IDLE_CEILING_MS

    /** A helper counts while HQ can reach it and it has not ended: a helper on a computer that is off needs nothing from this phone. */
    fun liveHelpers(rows: List<HqClient.HelperRow>): Int =
        rows.count { !it.archived && it.status == "running" && it.reachable && it.alive != false }

    /** Edge sessions count until they end or wait for CI, the same line the progress notice draws ([example.hq.spike.edge.EdgeProgressNotification.isCpuIdlePhase]). */
    fun liveEdge(phases: Collection<String>): Int =
        phases.count { !example.hq.spike.edge.EdgeProgressNotification.isCpuIdlePhase(it) }

    private const val SHORT_FRAME = 600

    /** The small frames that say the helper list moved. Long frames are chat text and never one of these. */
    fun helpersMoved(frame: String): Boolean =
        frame.length < SHORT_FRAME && (frame.contains("\"helpers:change\"") || frame.contains("\"session:changed\""))
}
