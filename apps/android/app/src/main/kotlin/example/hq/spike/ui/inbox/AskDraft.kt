package example.hq.spike.ui.inbox

import example.hq.spike.data.AskFacts
import example.hq.spike.data.AskQuestion
import org.json.JSONArray
import org.json.JSONObject

/** What the owner has picked so far on one question: option ids, and whether Other is chosen with its words. */
data class AskPick(val picked: List<String> = emptyList(), val other: Boolean = false, val text: String = "")

/** The draft of a whole card, by question id. Plain data so the rules below are tested without a screen. */
typealias AskDraft = Map<String, AskPick>

/** The rules of an ask card: what starts picked, when Send is ready, and the answer that goes out. */
object AskDrafts {
    /** The longest Other text the server takes. */
    const val MAX_OTHER = 500

    /** HQ's recommended option picked on each question (every recommended one on a multi question). */
    fun initial(questions: List<AskQuestion>): AskDraft = questions.associate { q ->
        val recommended = q.options.filter { it.recommended }.map { it.id }
        q.id to AskPick(if (q.multi) recommended else recommended.take(1))
    }

    /** Taps an option: a single question swaps its pick and closes Other, a multi question toggles it. */
    fun pickOption(draft: AskDraft, q: AskQuestion, optionId: String): AskDraft {
        val cur = draft[q.id] ?: AskPick()
        val next = if (!q.multi) {
            AskPick(listOf(optionId), other = false, text = cur.text)
        } else {
            cur.copy(picked = if (optionId in cur.picked) cur.picked - optionId else cur.picked + optionId)
        }
        return draft + (q.id to next)
    }

    /** Taps Other: a single question drops its option, a multi question keeps them and toggles the field. */
    fun pickOther(draft: AskDraft, q: AskQuestion): AskDraft {
        val cur = draft[q.id] ?: AskPick()
        val next = if (!q.multi) AskPick(emptyList(), other = true, text = cur.text) else cur.copy(other = !cur.other)
        return draft + (q.id to next)
    }

    fun typeOther(draft: AskDraft, questionId: String, text: String): AskDraft {
        val cur = draft[questionId] ?: AskPick()
        return draft + (questionId to cur.copy(other = true, text = text.take(MAX_OTHER)))
    }

    /** Every question has a pick, or Other with something typed. */
    fun ready(questions: List<AskQuestion>, draft: AskDraft): Boolean = questions.isNotEmpty() && questions.all { q ->
        val p = draft[q.id] ?: return@all false
        p.picked.isNotEmpty() || (p.other && p.text.isNotBlank())
    }

    /** The answer as sent: option ids, and the owner's own words under Other, untouched but for the edges. Typed words with Other closed are dropped. */
    fun answers(questions: List<AskQuestion>, draft: AskDraft): JSONObject {
        val out = JSONObject()
        for (q in questions) {
            val p = draft[q.id] ?: AskPick()
            val words = if (p.other) p.text.trim() else ""
            out.put(q.id, JSONObject().put("options", JSONArray(p.picked)).put("other", if (words.isEmpty()) JSONObject.NULL else words))
        }
        return out
    }

    /** A button's answer with no card: [optionId] on the one question the notice carries. */
    fun quickAnswers(questionId: String, optionId: String): JSONObject =
        JSONObject().put(questionId, JSONObject().put("options", JSONArray(listOf(optionId))).put("other", JSONObject.NULL))

    /** What a free-text reply from a notice sends: only Other, with the owner's words. Null when nothing was typed. */
    fun otherAnswers(questionId: String, text: String): JSONObject? {
        val words = text.trim().take(MAX_OTHER)
        if (words.isEmpty()) return null
        return JSONObject().put(questionId, JSONObject().put("options", JSONArray()).put("other", words))
    }

    /** What was chosen, in the owner's words, for the line that confirms it: option labels and the typed words, joined. */
    fun words(questions: List<AskQuestion>, draft: AskDraft): String {
        val parts = mutableListOf<String>()
        for (q in questions) {
            val p = draft[q.id] ?: continue
            for (id in p.picked) q.options.firstOrNull { it.id == id }?.let { parts += it.label }
            if (p.other && p.text.isNotBlank()) parts += p.text.trim()
        }
        return parts.joinToString(", ")
    }

    /** The questions a card shows: at most [AskFacts.MAX_QUESTIONS]. */
    fun shown(ask: AskFacts): List<AskQuestion> = ask.questions.take(AskFacts.MAX_QUESTIONS)
}
