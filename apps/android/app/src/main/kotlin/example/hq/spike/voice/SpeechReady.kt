package example.hq.spike.voice

/** Runs [work] on the speech thread after [delayMs]; the answer calls it off if it has not started. */
fun interface Later {
    fun run(delayMs: Long, work: () -> Unit): () -> Unit
}

/**
 * Has the speech model in memory before the microphone is tapped, and lets it go when that is no longer worth its memory
 * (about 70 MB): a while after HQ leaves the screen, and when the phone says it is short. Loading and letting go both run on one
 * thread, so they never cross. [want] and [left] come from the screens, [memoryLow] from Android.
 */
class SpeechReady(
    /** The owner's "Keep speech ready" switch. Off: nothing is loaded ahead of a tap, and the model goes as soon as HQ does. */
    private val keepOn: () -> Boolean,
    private val modelOnPhone: () -> Boolean,
    private val inFront: () -> Boolean,
    private val loaded: () -> Boolean,
    private val load: () -> Unit,
    /** False when someone is listening or the model is still loading; true when nothing is held any more. */
    private val unload: () -> Boolean,
    private val phoneShort: () -> Boolean,
    private val letGoForMemory: () -> Unit,
    private val later: Later,
    private val now: () -> Long,
) {
    private var callOff: (() -> Unit)? = null
    private var quietUntil = 0L

    /** The chat came to the front, the message box was tapped or the voice sheet opened: a tap on a microphone may be next. */
    @Synchronized
    fun want(afterMs: Long = 0) {
        cancel()
        // After the phone ran short, loading ahead again at once would only be undone: a tap still loads it.
        if (!keepOn() || loaded() || now() < quietUntil) return
        callOff = later.run(afterMs) {
            if (keepOn() && !loaded() && !phoneShort() && modelOnPhone()) runCatching(load)
        }
    }

    /** A screen of HQ's went out of sight. */
    @Synchronized
    fun left() {
        // The voice sheet closing over the chat is not leaving.
        if (inFront()) return
        cancel()
        letGoIn(if (keepOn()) KEEP_AFTER_MS else 0)
    }

    /** Android asked for memory back. */
    @Synchronized
    fun memoryLow() {
        cancel()
        quietUntil = now() + QUIET_AFTER_SHORT_MS
        later.run(0) {
            val held = loaded()
            val gone = unload()
            if (!gone) retry()
            if (gone && held) letGoForMemory()
        }
    }

    /** The switch was turned: on loads at once, off frees at once. */
    @Synchronized
    fun switched(on: Boolean) {
        if (on) return want()
        cancel()
        letGoIn(0)
    }

    private fun letGoIn(delayMs: Long) {
        callOff = later.run(delayMs) { if (!unload()) retry() }
    }

    @Synchronized
    private fun retry() = letGoIn(RETRY_MS)

    private fun cancel() {
        callOff?.invoke()
        callOff = null
    }

    companion object {
        /** The wait after the chat comes to the front, so the first screen is drawn before the model is read. */
        const val AFTER_RESUME_MS = 1_000L
        const val KEEP_AFTER_MS = 5 * 60_000L
        const val QUIET_AFTER_SHORT_MS = 10 * 60_000L
        const val RETRY_MS = 60_000L
    }
}
