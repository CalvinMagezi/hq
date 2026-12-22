package example.hq.spike.ui.chat

import androidx.annotation.StringRes
import example.hq.spike.R
import example.hq.spike.data.ToolStep
import org.json.JSONException
import org.json.JSONObject

/** One line of "What I did": a sentence from the catalogue and the names that go in it. */
data class StepLine(@StringRes val res: Int, val args: List<String> = emptyList())

/**
 * The plain words for what a reply did. HQ decides the line for each tool call (crates/hq-core/src/step_words.rs) and sends a
 * key and its names with the step; the phone only draws it, from the generated [STEP_STRINGS].
 */
object ToolWords {
    /** The line for one step. A step HQ sent no words for (an older HQ) still names its tool, never a blank. */
    fun line(step: ToolStep): StepLine {
        val words = step.words
        val known = words?.let { STEP_STRINGS[it.key] }
            ?: return StepLine(R.string.step_used, listOf(step.name.replace('_', ' ').trim().ifEmpty { step.name }))
        return StepLine(known.done, known.params.map { words.params[it].orEmpty() })
    }

    /** Every step as a line, with a run of the same line said once ("Checked your tasks" three times reads once). */
    fun lines(steps: List<ToolStep>): List<StepLine> =
        steps.map(::line).fold(mutableListOf<StepLine>()) { out, l -> out.apply { if (lastOrNull() != l) add(l) } }

    /** The tool a step really called and its arguments: the gateway's `hq_call` carries the real tool in its arguments. */
    internal fun call(step: ToolStep): Pair<String, JSONObject?> {
        val args = try {
            step.args?.takeIf { it.isNotBlank() }?.let { JSONObject(it) }
        } catch (e: JSONException) {
            null
        }
        if (step.name != "hq_call" || args == null) return step.name to args
        val inner = text(args, "tool") ?: text(args, "name") ?: return step.name to args
        return inner to (args.optJSONObject("args") ?: args.optJSONObject("arguments"))
    }

    private fun text(args: JSONObject, key: String): String? = (args.opt(key) as? String)?.takeIf { it.isNotBlank() }
}
