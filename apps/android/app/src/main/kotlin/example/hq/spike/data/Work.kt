package example.hq.spike.data

import org.json.JSONObject

/** A step a job took, and whether it has finished. */
data class WorkStep(val words: StepWords, val done: Boolean)

/** The [WorkItem.agent] of a helper that runs inside HQ, on the phone itself: it has no session to open. */
const val OWN_AGENT = "hq"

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
    /** A helper at its own prompt with nothing running just now. */
    val idle: Boolean = false,
) {
    /** One of HQ's own helpers, not a coding agent on a computer. */
    val own get() = !job && agent == OWN_AGENT

    companion object {
        /** Anything without an id or of a kind this app does not know is left out. */
        fun from(o: JSONObject): WorkItem? {
            val id = o.optString("id").ifEmpty { return null }
            val kind = o.optString("kind")
            if (kind != "job" && kind != "helper") return null
            return WorkItem(
                id = id, job = kind == "job", waiting = o.optString("state") == "waiting", idle = o.optString("state") == "idle",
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

/**
 * One thing HQ is watching or running by itself (`GET /api/watching`): a watch, pull request checks, a routine or the
 * timed watch of a Telegram or Discord chat.
 */
data class Watched(
    /** `watch`, `pull_requests`, `routine` or `chat_watch`: which stop it takes. */
    val source: String,
    val id: String,
    val title: String,
    /** What it waits for, or when it runs. */
    val about: String = "",
    val everyMinutes: Int = 0,
    val last: String = "",
    val until: String = "",
    /** Why it cannot be checked, or what it needs from the owner. */
    val problem: String = "",
) {
    /** A routine is paused, so the chat can bring it back. */
    val pauses get() = source == "routine"

    companion object {
        private val SOURCES = setOf("watch", "pull_requests", "routine", "chat_watch")

        fun list(text: String): List<Watched> {
            val items = JSONObject(text).getJSONArray("items")
            return (0 until items.length()).mapNotNull { i ->
                val o = items.getJSONObject(i)
                val source = o.optString("source")
                val id = o.optString("id")
                if (id.isEmpty() || source !in SOURCES) return@mapNotNull null
                Watched(
                    source = source, id = id, title = o.optString("title"), about = o.optString("about"),
                    everyMinutes = o.optInt("every_minutes"), last = o.optStringOrNull("last").orEmpty(),
                    until = o.optStringOrNull("until").orEmpty(), problem = o.optStringOrNull("problem").orEmpty(),
                )
            }
        }
    }
}

suspend fun HqClient.watching(): List<Watched> = send(authed("/api/watching").build()) { Watched.list(it) }

suspend fun HqClient.stopWatched(item: Watched) {
    send(authed("/api/watching/${item.source}/${java.net.URLEncoder.encode(item.id, "UTF-8")}/stop").post(HqClient.EMPTY_JSON).build()) { }
}
