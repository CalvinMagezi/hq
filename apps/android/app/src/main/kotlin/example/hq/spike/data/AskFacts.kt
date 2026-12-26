package example.hq.spike.data

import org.json.JSONObject

/** One choice HQ offers inside an ask. [recommended] is HQ's own pick; [consequence] is one line on what picking it does. */
data class AskOption(
    val id: String,
    val label: String,
    val recommended: Boolean = false,
    val description: String? = null,
    val consequence: String? = null,
)

/** One question of an ask: 1 to 4 per ask, 2 to 4 options each. "Other" with the owner's words is always added by the app, never sent. */
data class AskQuestion(
    val id: String,
    val header: String,
    val question: String,
    val multi: Boolean,
    val options: List<AskOption>,
)

/** The two buttons a notice may carry for a one-question, single-choice, low-risk ask: the question and its top options, recommended first. */
data class AskQuick(val questionId: String, val options: List<AskOption>)

/**
 * A sign-in HQ is driving that waits for this phone (`ask.sign_in`): who it is with, and the number to enter in the authenticator app
 * when the page shows one. The number is on the card while it waits and nowhere else.
 */
data class AskSignIn(val site: String, val number: String?)

/**
 * The structured question HQ asked the owner (`ask_owner`), as the server sends it in an item's `metadata.ask`. [risk] is `R0` to `R3`
 * and is worked out by HQ from the options, never by the model. Such an item carries no approval, so it is never answered with Allow.
 */
data class AskFacts(
    val askId: String,
    val title: String,
    val context: String?,
    val urgency: String?,
    val risk: String,
    val confidence: Double?,
    /** `pending`, `parked`, `answered`, `declined`, `snoozed` or `expired`. */
    val status: String,
    /** When a snoozed ask comes back, in epoch seconds; null otherwise. */
    val snoozedUntil: Long?,
    val questions: List<AskQuestion>,
    val quick: AskQuick?,
    /** HQ's reminder count while the question waits unanswered: 2 or 3 (the first notice is the question itself); null before that and once it is settled or put off. */
    val nudgeTry: Int? = null,
    /** True on the third and last reminder. */
    val nudgeLast: Boolean = false,
    /** Set when the question is about a sign-in that waits for this phone. */
    val signIn: AskSignIn? = null,
) {
    /** Still waiting on the owner: a put-off ask is open too, it only came back later. */
    val open: Boolean get() = status != "answered" && status != "declined" && status != "expired"

    companion object {
        /** The most questions a card holds; the server holds HQ to the same limit, so a card never drops one the answer needs. */
        const val MAX_QUESTIONS = 4

        /** The ask in an item's metadata, or null when it has none or it is unreadable (no id, or no question with an option). */
        fun parse(meta: JSONObject?): AskFacts? {
            val a = meta?.optJSONObject("ask") ?: return null
            val id = a.optString("ask_id", "").ifBlank { return null }
            val questions = a.optJSONArray("questions").objects().mapNotNull { q -> question(q) }
            if (questions.isEmpty()) return null
            val risk = a.optString("risk", "R1").takeIf { it in TIERS } ?: "R1"
            return AskFacts(
                askId = id,
                title = a.optString("title", "").trim(),
                context = text(a, "context"),
                urgency = text(a, "urgency"),
                risk = risk,
                confidence = if (a.has("confidence") && !a.isNull("confidence")) a.optDouble("confidence") else null,
                status = a.optString("status", "pending"),
                snoozedUntil = if (a.has("snoozed_until") && !a.isNull("snoozed_until")) a.optLong("snoozed_until") else null,
                questions = questions,
                quick = quick(a.optJSONObject("quick")),
                nudgeTry = a.optJSONObject("nudge")?.optInt("try", 0)?.takeIf { it >= 2 },
                nudgeLast = a.optJSONObject("nudge")?.optBoolean("last", false) ?: false,
                signIn = signIn(a.optJSONObject("sign_in")),
            )
        }

        private val TIERS = setOf("R0", "R1", "R2", "R3")

        /** The sign-in facts, keeping the number only when it is one a person can type into an authenticator: one to three digits. */
        private fun signIn(o: JSONObject?): AskSignIn? {
            val site = o?.let { text(it, "site") } ?: return null
            return AskSignIn(site, text(o, "number")?.takeIf { n -> n.length <= 3 && n.all(Char::isDigit) })
        }

        private fun text(o: JSONObject, key: String): String? = if (o.isNull(key)) null else o.optString(key, "").trim().ifBlank { null }

        private fun option(o: JSONObject): AskOption? {
            val id = o.optString("id", "").ifBlank { return null }
            val label = o.optString("label", "").trim().ifBlank { return null }
            return AskOption(id, label, o.optBoolean("recommended", false), text(o, "description"), text(o, "consequence"))
        }

        private fun question(q: JSONObject): AskQuestion? {
            val id = q.optString("id", "").ifBlank { return null }
            val options = q.optJSONArray("options").objects().mapNotNull { option(it) }
            if (options.isEmpty()) return null
            return AskQuestion(id, q.optString("header", "").trim(), q.optString("question", "").trim(), q.optBoolean("multi", false), options)
        }

        private fun quick(q: JSONObject?): AskQuick? {
            q ?: return null
            val id = q.optString("question_id", "").ifBlank { return null }
            val options = q.optJSONArray("options").objects().mapNotNull { option(it) }.take(2)
            return if (options.isEmpty()) null else AskQuick(id, options)
        }
    }
}
