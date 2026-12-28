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

    /** The step keys (step_words.rs) that begin like this are about one thing, so the pause after them can say so. */
    private val AFTER: List<Pair<Int, List<String>>> = listOf(
        R.string.chat_live_after_web to listOf("web_", "browser_"),
        R.string.chat_live_after_notes to listOf("note"),
        R.string.chat_live_after_computer to listOf("command_", "program_", "terminal_", "computer", "screen_", "job_"),
        R.string.chat_live_after_files to listOf("file_", "files_", "code_", "document_", "gdoc_", "form_"),
        R.string.chat_live_after_tasks to listOf("task"),
        R.string.chat_live_after_mail to listOf("mail_"),
    )

    private val KEYS: Map<Int, String> = STEP_STRINGS.entries.associate { it.value.done to it.key }

    /**
     * The line above a reply that has no step running: before the first step, between steps, and once the words start.
     * [last] is the last finished step. Every answer but the reading and writing ones takes the number done.
     */
    @StringRes
    fun idle(writing: Boolean, done: Int, last: StepLine? = null): Int {
        if (writing) return R.string.chat_live_writing
        if (done == 0) return R.string.chat_live_reading
        val key = last?.let { KEYS[it.res] }.orEmpty()
        return AFTER.firstOrNull { (_, starts) -> starts.any(key::startsWith) }?.first ?: R.string.chat_live_next_step
    }
}
