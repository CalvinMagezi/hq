package example.hq.spike.data

import android.content.Context
import android.os.Handler
import android.os.Looper
import example.hq.spike.BuildConfig
import example.hq.spike.update.AppVisibility
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.runBlocking

/**
 * While the app is on screen, notices when its main thread stops answering for [STALL_MS] and tells the owner's own HQ which
 * line it was on, the same way a crash is told ([FaultReports]): a class, a method and a line, never anything that was on screen.
 * Android records only freezes long enough to kill the app, and the ones the owner feels are far shorter.
 */
object StallWatch {
    const val STALL_MS = 1_000L
    private const val BEAT_MS = 500L
    private const val AWAY_MS = 3_000L
    /** The words HQ looks for to say "froze" and not "stopped" (`kept/release.rs`). */
    const val WHAT = "App froze for over a second"

    fun start(app: Context) {
        val main = Handler(Looper.getMainLooper())
        val told = HashSet<String>()
        Thread({
            while (true) {
                if (!AppVisibility.visible) {
                    Thread.sleep(AWAY_MS)
                    continue
                }
                val place = stalledAt({ main.post(it) }, STALL_MS) { Looper.getMainLooper().thread.stackTrace }
                // Once for each line in this run of the app, and not for a stall that ran on after the owner left the screen.
                if (place != null && AppVisibility.visible && told.add(place)) runCatching { report(app, place) }
                Thread.sleep(BEAT_MS)
            }
        }, "hq-stalls").apply { isDaemon = true }.start()
    }

    /** Null when [post] got its turn within [stallMs]; else the line the thread was on, read while it was still stuck. */
    fun stalledAt(post: (Runnable) -> Unit, stallMs: Long, stack: () -> Array<StackTraceElement>): String? {
        val answered = CountDownLatch(1)
        post(Runnable { answered.countDown() })
        if (answered.await(stallMs, TimeUnit.MILLISECONDS)) return null
        val at = place(stack())
        answered.await()
        return at
    }

    /**
     * HQ's own innermost line, or, for a stall wholly inside a library, the innermost line that has a number. A release
     * build folds many lambdas, HQ's and the libraries', into one class named after whichever came first, so a frame of
     * such a class says nothing about where the thread was and is passed over.
     */
    fun place(stack: Array<StackTraceElement>): String {
        val named = stack.filterNot { "\$\$ExternalSynthetic" in it.className }
        val at = named.firstOrNull { it.className.startsWith("example.hq.") }
            ?: named.firstOrNull { it.lineNumber > 0 && !it.className.startsWith("java.") && !it.className.startsWith("android.os.") }
        return at?.let(FaultReports::spot).orEmpty()
    }

    private fun report(app: Context, place: String) {
        FaultReports.keep(app.filesDir, FaultReports.Fault(WHAT, place, BuildConfig.VERSION_NAME))
        // Sent now if HQ answers; if not, it goes with the next send.
        runBlocking { FaultReports.send(app, HqServices.get(app).background) }
    }
}
