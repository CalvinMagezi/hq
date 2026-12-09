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
 */
suspend fun pollWhileShown(everyMs: Long, onScreen: StateFlow<Boolean> = AppVisibility.onScreen, step: suspend () -> Unit) {
    onScreen.collectLatest { shown ->
        if (!shown) return@collectLatest
        while (true) {
            step()
            delay(everyMs)
        }
    }
}

/** How long a once-a-second housekeeping loop waits: its own beat while the screen is in front, a slower one while it is away. */
fun beatMs(frontMs: Long, awayMs: Long, onScreen: Boolean = AppVisibility.visible): Long = if (onScreen) frontMs else awayMs
