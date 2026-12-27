package example.hq.spike.data

import example.hq.spike.update.AppVisibility
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.collectLatest

/**
 * Runs [step] and then again every [everyMs], but only while the app's screen is in front. The view models live as long as the
 * process, and the hub service keeps the process alive with the screen off, so a plain loop would keep asking hq for lists nobody
 * is looking at. When the app comes back the loop starts again with a step at once, so the first thing on screen is fresh.
 * What must reach the owner with the app closed (a question waiting, a reminder) goes through the hub service's alert watch instead.
 *
 * [onReturnAfterMs] holds back the step made on the way back, not the first one: the list from before is still there, and on a slow
 * phone that also runs HQ, every list asked for in the same instant takes the processor from the screen being drawn and touched.
 */
suspend fun pollWhileShown(everyMs: Long, onScreen: StateFlow<Boolean> = AppVisibility.onScreen, onReturnAfterMs: Long = 0, step: suspend () -> Unit) {
    var shownBefore = false
    onScreen.collectLatest { shown ->
        if (!shown) return@collectLatest
        if (shownBefore) delay(onReturnAfterMs)
        shownBefore = true
        while (true) {
            step()
            delay(everyMs)
        }
    }
}

/**
 * Runs [read] when [moved] counts up while the app is on screen. A burst of counts is folded into one read, a count that
 * arrives during a read gets one more, and counts missed while the app was away are read on the way back.
 */
suspend fun readWhenMoved(moved: StateFlow<Int>, onScreen: StateFlow<Boolean> = AppVisibility.onScreen, settleMs: Long = SETTLE_MS, read: suspend () -> Unit) {
    var seen = moved.value
    onScreen.collectLatest { shown ->
        if (!shown) return@collectLatest
        moved.collect { count ->
            if (count == seen) return@collect
            delay(settleMs)
            val covered = moved.value
            read()
            seen = covered
        }
    }
}

/** How long the lists that are not on the first screen wait after a return to the app. */
const val AFTER_RETURN_MS = 1_500L

/** The server sends a change and then the new counts; this long folds them into one read. */
private const val SETTLE_MS = 150L

/** How long a once-a-second housekeeping loop waits: its own beat while the screen is in front, a slower one while it is away. */
fun beatMs(frontMs: Long, awayMs: Long, onScreen: Boolean = AppVisibility.visible): Long = if (onScreen) frontMs else awayMs
