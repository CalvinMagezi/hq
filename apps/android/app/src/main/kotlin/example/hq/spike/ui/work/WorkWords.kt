package example.hq.spike.ui.work

import example.hq.spike.R
import example.hq.spike.data.StepWords
import example.hq.spike.data.WorkItem
import example.hq.spike.ui.chat.LiveWords
import example.hq.spike.ui.chat.STEP_STRINGS
import example.hq.spike.ui.chat.StepLine
import example.hq.spike.ui.helpers.HelperWords
import example.hq.spike.ui.shell.Words
import java.time.LocalDateTime

/** The words the Work screen uses, kept out of the screen so they can be tested. */
object WorkWords {
    fun title(w: Words, item: WorkItem): String =
        item.title.ifBlank { w.s(R.string.work_helper_unnamed, HelperWords.agentName(w, item.agent)) }

    /** What it is doing: the step running now, else the one just done, else that it is at work. */
    fun doing(w: Words, item: WorkItem): String {
        if (item.waiting) return w.s(R.string.work_waiting)
        if (item.idle) return w.s(R.string.work_idle)
        if (item.onHelper) return w.s(R.string.work_on_helper)
        return item.now?.let { running(w, it) } ?: item.last?.let { done(w, it) } ?: w.s(R.string.work_working)
    }

    /** Heads an open job: the step running now, else that it is at work. Finished steps are listed under it. */
    fun heading(w: Words, item: WorkItem): String = when {
        item.onHelper -> w.s(R.string.work_on_helper)
        else -> item.now?.let { running(w, it) } ?: w.s(R.string.work_working)
    }

    /** A finished step, or null for one this app has no words for. */
    fun done(w: Words, words: StepWords): String? =
        STEP_STRINGS[words.key]?.let { s -> w.s(s.done, *s.params.map { words.params[it].orEmpty() }.toTypedArray()) }

    private fun running(w: Words, words: StepWords): String? {
        val line = STEP_STRINGS[words.key]?.let { StepLine(it.done, it.params.map { p -> words.params[p].orEmpty() }) } ?: return null
        return LiveWords.present(line)?.let { w.s(it.res, *it.args.toTypedArray()) }
    }

    /** Who runs it and for how long: "Your job, 8 min". */
    fun who(w: Words, item: WorkItem, now: LocalDateTime): String {
        val who = if (item.job) w.s(R.string.work_your_job) else w.s(R.string.work_helper_on, HelperWords.agentName(w, item.agent), HelperWords.placeName(w, item.host))
        val age = HelperWords.span(w, item.since, now) ?: return who
        return w.s(R.string.work_who_since, who, age)
    }
}
