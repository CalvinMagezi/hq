package example.hq.spike.data

import org.json.JSONObject

/** A step a job took, and whether it has finished. */
data class WorkStep(val words: StepWords, val done: Boolean)

/** One thing running beside the main chat (`GET /api/work`): a job sent beside a reply, or a helper at work. */
data class WorkItem(
    val id: String,
    val job: Boolean,
    /** Stopped until the owner answers. */
    val waiting: Boolean,
    /** Empty for a helper nobody named. */
    val title: String,
    /** When it started, as HQ writes it. */
    val since: String,
    /** A job: the step running now, else the last one it finished. */
    val now: StepWords? = null,
    val last: StepWords? = null,
    /** A job's latest steps, oldest first. */
    val steps: List<WorkStep> = emptyList(),
    /** A job whose own reply is over while a helper it started still works. */
    val onHelper: Boolean = false,
    /** A helper: its agent and its computer. */
    val agent: String = "",
    val host: String = "",
) {
    companion object {
        /** Anything without an id or of a kind this app does not know is left out. */
        fun from(o: JSONObject): WorkItem? {
            val id = o.optString("id").ifEmpty { return null }
            val kind = o.optString("kind")
            if (kind != "job" && kind != "helper") return null
            return WorkItem(
                id = id, job = kind == "job", waiting = o.optString("state") == "waiting",
                title = o.optStringOrNull("title").orEmpty(), since = o.optString("since"),
                now = o.optJSONObject("now").toStepWords(), last = o.optJSONObject("last").toStepWords(), steps = steps(o),
                onHelper = o.optBoolean("on_helper"), agent = o.optString("agent"), host = o.optString("host"),
            )
        }

        private fun steps(o: JSONObject): List<WorkStep> {
            val list = o.optJSONArray("steps") ?: return emptyList()
            return (0 until list.length()).mapNotNull { i ->
                val step = list.optJSONObject(i)
                step?.optJSONObject("words").toStepWords()?.let { WorkStep(it, step.optBoolean("done")) }
            }
        }

        fun list(text: String): List<WorkItem> {
            val items = JSONObject(text).getJSONArray("items")
            return (0 until items.length()).mapNotNull { from(items.getJSONObject(it)) }
        }
    }
}

suspend fun HqClient.work(): List<WorkItem> = send(authed("/api/work").build()) { WorkItem.list(it) }
