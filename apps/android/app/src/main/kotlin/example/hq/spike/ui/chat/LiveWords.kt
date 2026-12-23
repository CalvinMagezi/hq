package example.hq.spike.ui.chat

import androidx.annotation.StringRes
import example.hq.spike.R

/**
 * The words for a step that is running now ("Reading a page on example.com…"), where [ToolWords] gives the words for one that is
 * done ("Read a page on example.com"). The sentences are in the shared catalogue as `live_step_*`, paired with `step_*` by the
 * generated [STEP_STRINGS]. A line with no pair falls back to a plain one, never to a blank one.
 */
object LiveWords {
    private val RUNNING: Map<Int, Int> = STEP_STRINGS.values.associate { it.done to it.running }

    /** The running-step sentence for a done-step [line], with the same name in it; null when the catalogue has no live words for it. */
    fun present(line: StepLine): StepLine? = RUNNING[line.res]?.let { StepLine(it, line.args) }

    /** The line above a reply that has no step running: before the first step, between steps, and once the words start. */
    @StringRes
    fun idle(writing: Boolean, done: Int): Int = when {
        writing -> R.string.chat_live_writing
        done == 0 -> R.string.chat_live_reading
        else -> R.string.chat_live_next_step
    }
}
