package example.hq.spike.ui.settings

import android.content.Context
import example.hq.spike.R
import example.hq.spike.ui.shell.Words
import org.json.JSONObject
import java.io.File

/** One Copilot model HQ can use, as `/api/models` lists it. Nothing here is a fixed list: a new model appears when Copilot adds it. */
data class PickModel(val id: String, val name: String, val vendor: String?, val context: Long?, val million: Boolean, val preview: Boolean, val active: Boolean, val background: Boolean = false)

/** A configured AI service that is not in the Copilot list. [backend] is what HQ is told to switch to; [service] is whose it is, and [plan] marks the ChatGPT plan's own entry. */
data class PickBackend(val backend: String, val model: String?, val host: String?, val active: Boolean, val background: Boolean = false, val service: String? = null, val plan: Boolean = false)

/** One model of the owner's ChatGPT plan. */
data class PlanPick(val model: String, val name: String, val active: Boolean) {
    /** What the sheet hands back for this row, so it is not mistaken for a Copilot model of the same name. */
    val pickId: String get() = PREFIX + model

    companion object {
        const val PREFIX = "chatgpt:"
    }
}

data class ModelList(val activeModel: String, val models: List<PickModel>, val others: List<PickBackend>, val stale: Boolean, val plan: List<PlanPick> = emptyList()) {
    /** What the owner reads for [id], a model id or a service name. */
    fun nameOf(id: String): String =
        models.firstOrNull { it.id == id }?.name ?: plan.firstOrNull { it.pickId == id }?.name ?: others.firstOrNull { it.backend == id }?.let { it.model ?: it.backend } ?: id

    /** Copilot models grouped by their maker, makers in the order the list first names them. */
    fun byVendor(): List<Pair<String?, List<PickModel>>> = models.groupBy { it.vendor?.takeIf { v -> v.isNotBlank() } }.toList()

    /** The other services as the main pick lists them: the plan's own entry is left out when its models are listed. */
    val mainOthers: List<PickBackend> get() = if (plan.isEmpty()) others else others.filterNot { it.plan }

    val isEmpty: Boolean get() = models.isEmpty() && others.isEmpty() && plan.isEmpty()

    companion object {
        fun parse(json: JSONObject): ModelList {
            val models = json.optJSONArray("copilot")?.let { a ->
                (0 until a.length()).mapNotNull { i ->
                    val m = a.optJSONObject(i) ?: return@mapNotNull null
                    val id = m.optString("id").takeIf { it.isNotBlank() } ?: return@mapNotNull null
                    PickModel(
                        id = id,
                        name = m.optString("name").takeIf { it.isNotBlank() } ?: id,
                        vendor = m.optString("vendor").takeIf { it.isNotBlank() && it != "null" },
                        context = if (m.isNull("context")) null else m.optLong("context").takeIf { it > 0 },
                        million = m.optBoolean("million"),
                        preview = m.optBoolean("preview"),
                        active = m.optBoolean("active"),
                        background = m.optBoolean("background"),
                    )
                }
            } ?: emptyList()
            val others = json.optJSONArray("chain")?.let { a ->
                (0 until a.length()).mapNotNull { i ->
                    val b = a.optJSONObject(i) ?: return@mapNotNull null
                    val name = b.optString("backend").takeIf { it.isNotBlank() } ?: return@mapNotNull null
                    PickBackend(
                        name,
                        b.optString("model").takeIf { it.isNotBlank() && it != "null" },
                        b.optString("host").takeIf { it.isNotBlank() && it != "null" },
                        b.optBoolean("active"),
                        b.optBoolean("background"),
                        b.optString("service").takeIf { it.isNotBlank() && it != "null" },
                        b.optBoolean("plan"),
                    )
                }
            } ?: emptyList()
            val plan = json.optJSONArray("chatgpt")?.let { a ->
                (0 until a.length()).mapNotNull { i ->
                    val m = a.optJSONObject(i) ?: return@mapNotNull null
                    val id = m.optString("id").takeIf { it.isNotBlank() } ?: return@mapNotNull null
                    PlanPick(id, m.optString("name").takeIf { it.isNotBlank() } ?: id, m.optBoolean("active"))
                }
            } ?: emptyList()
            return ModelList(json.optString("active_model"), models, others, json.optBoolean("stale"), plan)
        }
    }
}

/** The sheet that picks the model. [list] is what is shown, [offline] says it is the copy kept on the phone, [picking] is the id being switched to. [status] is the HTTP status HQ answered the list with when it answered with an error, so the sheet can say "HQ is older than this app" instead of "HQ could not be reached". */
data class ModelSheet(val list: ModelList? = null, val loading: Boolean = true, val offline: Boolean = false, val picking: String? = null, val error: String? = null, val status: Int = 0, val background: Boolean = false)

object ModelWords {
    /** "1M context", "200K context", or nothing when Copilot does not say. */
    fun context(w: Words, m: PickModel): String? = when {
        m.million -> w.s(R.string.settings_model_context_m)
        m.context == null -> null
        else -> w.s(R.string.settings_model_context_k, (m.context / 1000).coerceAtLeast(1))
    }

    /** The second line of a model's row: its context, and Preview when Copilot calls it that. */
    fun detail(w: Words, m: PickModel): String = listOfNotNull(context(w, m), if (m.preview) w.s(R.string.settings_model_preview) else null).joinToString(" · ")

    /** Why a pick did not happen. HQ's own reason is shown when it gave one (a 400), so the owner is not left guessing. */
    fun failure(w: Words, background: Boolean, name: String, status: Int, reason: String?): String = when {
        status == 404 -> w.s(R.string.settings_model_old)
        background -> w.s(R.string.settings_background_failed)
        status == 400 && !reason.isNullOrBlank() -> w.s(R.string.settings_model_failed_why, name, reason)
        else -> w.s(R.string.settings_model_failed, name)
    }

    /** The second line of another service's row: whose it is, or where it runs when HQ does not say. */
    fun detail(b: PickBackend): String = listOfNotNull(b.model, b.service ?: b.host).joinToString(" · ")
}

/** The last list HQ sent, kept on the phone so the sheet has something to show when HQ is out of reach. */
object ModelCache {
    private fun file(c: Context) = File(c.filesDir, "model-list.json")

    fun read(c: Context): ModelList? = runCatching { ModelList.parse(JSONObject(file(c).readText())) }.getOrNull()

    fun write(c: Context, json: JSONObject) {
        runCatching { file(c).writeText(json.toString()) }
    }
}
