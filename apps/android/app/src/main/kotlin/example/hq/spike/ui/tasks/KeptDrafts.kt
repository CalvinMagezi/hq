package example.hq.spike.ui.tasks

/**
 * What was typed on a task's page and not sent (the comment box, send back, a new sub-task), kept per task while the app runs.
 * Back from the page used to drop it, and the one thing the page cannot do is ask first. Only the newest few tasks are kept.
 */
class KeptDrafts(private val max: Int = MAX_TASKS) {
    private val byTask = LinkedHashMap<String, Map<String, String>>()

    /** Remembers the words typed for [id]; nothing typed forgets what was kept. */
    fun keep(id: String, drafts: Map<String, String>) {
        val typed = drafts.filterValues { it.isNotBlank() }
        byTask.remove(id)
        if (typed.isEmpty()) return
        byTask[id] = typed
        while (byTask.size > max) byTask.remove(byTask.keys.first())
    }

    /** What was typed for [id] last time its page was open, or nothing. */
    fun of(id: String): Map<String, String> = byTask[id].orEmpty()

    companion object {
        const val MAX_TASKS = 20
    }
}
