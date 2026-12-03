package example.hq.spike.ui.chat

import androidx.annotation.StringRes
import example.hq.spike.R

/**
 * The words for a step that is running now ("Reading a page on example.com…"), where [ToolWords] gives the words for one that is
 * done ("Read a page on example.com"). The web has the same pairs in apps/hq-web/src/lib/liveLine.ts; the sentences are in the
 * shared catalogue as `live_step_*`. A step with no pair here falls back to a plain line, never to a blank one.
 */
object LiveWords {
    private val PRESENT: Map<Int, Int> = mapOf(
        R.string.step_web_search to R.string.live_step_web_search,
        R.string.step_web_search_for to R.string.live_step_web_search_for,
        R.string.step_web_fetch to R.string.live_step_web_fetch,
        R.string.step_web_fetch_site to R.string.live_step_web_fetch_site,
        R.string.step_web_worked to R.string.live_step_web_worked,
        R.string.step_notes_search to R.string.live_step_notes_search,
        R.string.step_notes_search_for to R.string.live_step_notes_search_for,
        R.string.step_note_read to R.string.live_step_note_read,
        R.string.step_note_read_named to R.string.live_step_note_read_named,
        R.string.step_note_saved to R.string.live_step_note_saved,
        R.string.step_note_saved_named to R.string.live_step_note_saved_named,
        R.string.step_note_updated to R.string.live_step_note_updated,
        R.string.step_note_updated_named to R.string.live_step_note_updated_named,
        R.string.step_note_moved to R.string.live_step_note_moved,
        R.string.step_note_deleted to R.string.live_step_note_deleted,
        R.string.step_notes_looked to R.string.live_step_notes_looked,
        R.string.step_notes_worked to R.string.live_step_notes_worked,
        R.string.step_notes_imported to R.string.live_step_notes_imported,
        R.string.step_document_made to R.string.live_step_document_made,
        R.string.step_document_read to R.string.live_step_document_read,
        R.string.step_picture_read to R.string.live_step_picture_read,
        R.string.step_picture_made to R.string.live_step_picture_made,
        R.string.step_tasks_checked to R.string.live_step_tasks_checked,
        R.string.step_task_added to R.string.live_step_task_added,
        R.string.step_task_added_named to R.string.live_step_task_added_named,
        R.string.step_tasks_added to R.string.live_step_tasks_added,
        R.string.step_tasks_updated to R.string.live_step_tasks_updated,
        R.string.step_task_commented to R.string.live_step_task_commented,
        R.string.step_task_removed to R.string.live_step_task_removed,
        R.string.step_tasks_worked to R.string.live_step_tasks_worked,
        R.string.step_memory_checked to R.string.live_step_memory_checked,
        R.string.step_memory_saved to R.string.live_step_memory_saved,
        R.string.step_chats_searched to R.string.live_step_chats_searched,
        R.string.step_earlier_result to R.string.live_step_earlier_result,
        R.string.step_helper_asked to R.string.live_step_helper_asked,
        R.string.step_helper_started to R.string.live_step_helper_started,
        R.string.step_helper_checked to R.string.live_step_helper_checked,
        R.string.step_command_ran to R.string.live_step_command_ran,
        R.string.step_files_looked to R.string.live_step_files_looked,
        R.string.step_files_changed to R.string.live_step_files_changed,
        R.string.step_code_looked to R.string.live_step_code_looked,
        R.string.step_code_saved to R.string.live_step_code_saved,
        R.string.step_code_worked to R.string.live_step_code_worked,
        R.string.step_google_used to R.string.live_step_google_used,
        R.string.step_owner_notified to R.string.live_step_owner_notified,
        R.string.step_watch_set to R.string.live_step_watch_set,
        R.string.step_watch_stopped to R.string.live_step_watch_stopped,
        R.string.step_watch_checked to R.string.live_step_watch_checked,
        R.string.step_skill_used to R.string.live_step_skill_used,
        R.string.step_skill_changed to R.string.live_step_skill_changed,
        R.string.step_plan_made to R.string.live_step_plan_made,
        R.string.step_progress_shared to R.string.live_step_progress_shared,
        R.string.step_hq_checked to R.string.live_step_hq_checked,
        R.string.step_writing_checked to R.string.live_step_writing_checked,
        R.string.step_used to R.string.live_step_used,
    )

    /** The running-step sentence for a done-step [line], with the same name in it; null when the catalogue has no live words for it. */
    fun present(line: StepLine): StepLine? = PRESENT[line.res]?.let { StepLine(it, line.arg) }

    /** The line above a reply that has no step running: before the first step, between steps, and once the words start. */
    @StringRes
    fun idle(writing: Boolean, done: Int): Int = when {
        writing -> R.string.chat_live_writing
        done == 0 -> R.string.chat_live_reading
        else -> R.string.chat_live_next_step
    }
}
