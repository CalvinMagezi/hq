package example.hq.spike.ui.chat

import android.content.SharedPreferences
import example.hq.spike.data.optStringOrNull
import org.json.JSONObject

/** One line of a brief. [start] is a task the line offers to begin; [act] is a one-tap action on the whole line (park_stale). */
data class BriefRow(val key: String, val text: String, val start: String?, val act: String? = null)

data class BriefGroup(val section: String, val rows: List<BriefRow>, val more: Int)

/**
 * The morning, midday or evening card HQ built from its own facts (`GET /api/briefs/current`). HQ decides whether there is
 * anything to say, and when; the phone only draws what comes back and carries the taps.
 */
data class Brief(val id: String, val slot: String, val headline: String, val groups: List<BriefGroup>) {
    /** The tasks the card offers to start, in order. */
    val offered: List<String> get() = groups.flatMap { g -> g.rows.mapNotNull { it.start } }
}

/** What a tap left behind: one line, and for the first three an Undo. */
enum class BriefReceipt { Acked, Snoozed, Skipped, Started, Tomorrow, Dismissed, Parked }

/** The line shown in place of the card after a tap. */
data class BriefReceiptState(val what: BriefReceipt, val id: String)

/** Whether the card is folded to one line, kept on this phone. */
class BriefFoldStore(private val prefs: SharedPreferences) {
    fun read(): Boolean = prefs.getBoolean(KEY, false)

    fun write(folded: Boolean) = prefs.edit().putBoolean(KEY, folded).apply()

    companion object {
        const val PREFS = "chat_brief"
        private const val KEY = "folded"
    }
}

object Briefs {
    /** The most tasks one tap on the big button starts. */
    const val MAX_START = 3

    /** How long the line after a tap stays, in milliseconds. */
    const val RECEIPT_MS = 8_000L

    private val slots = setOf("morning", "midday", "evening")

    /** The brief in HQ's answer, or none: no brief today, an HQ without the route, or a body that is not what HQ sends. */
    fun parse(body: String): Brief? {
        val root = try { JSONObject(body).optJSONObject("brief") } catch (e: org.json.JSONException) { null } ?: return null
        val id = root.optString("id").trim()
        val slot = root.optString("slot").trim()
        val inner = root.optJSONObject("brief") ?: return null
        val headline = inner.optString("headline").trim()
        if (id.isEmpty() || slot !in slots || headline.isEmpty()) return null
        val list = inner.optJSONArray("groups") ?: return null
        val groups = (0 until list.length()).mapNotNull { list.optJSONObject(it) }.mapNotNull { g ->
            val section = g.optString("section").trim()
            val rows = g.optJSONArray("rows")
            val parsed = if (rows == null) emptyList() else (0 until rows.length()).mapNotNull { rows.optJSONObject(it) }.mapNotNull { r ->
                val key = r.optString("key").trim()
                val text = r.optString("text").trim()
                // HQ sends null for a row that starts nothing, and Android's `optString` reads that as the word "null": a task to start on every row.
                val start = r.optStringOrNull("start")?.trim()?.ifEmpty { null }
                val act = r.optStringOrNull("act")?.trim()?.ifEmpty { null }
                if (key.isEmpty() || text.isEmpty()) null else BriefRow(key, text, start, act)
            }
            if (section.isEmpty() || parsed.isEmpty()) null else BriefGroup(section, parsed, g.optInt("more", 0))
        }
        return if (groups.isEmpty()) null else Brief(id, slot, headline, groups)
    }

    /** The tasks the big button starts: the first [MAX_START] the card offers. */
    fun startIds(b: Brief): List<String> = b.offered.take(MAX_START)

    /** Only a plain tap that changed the card's own state can be taken back. */
    fun canUndo(r: BriefReceipt): Boolean = r == BriefReceipt.Acked || r == BriefReceipt.Snoozed || r == BriefReceipt.Skipped

    /** HQ's own reason when it answered and refused the tap; null when it did not answer, or failed itself, and trying again may work. */
    fun whyFailed(status: Int, said: String?): String? = said?.takeIf { status in 400..499 && it.isNotBlank() }

    /** HQ no longer has this card: 404 it is gone, 409 it has ended. */
    fun isOver(status: Int): Boolean = status == 404 || status == 409

    /** The buttons along the foot of the card. */
    enum class Foot { Start, GotIt, Details, Snooze, Skip }

    /**
     * The foot of the card, in order. Skip today is on it open or closed: the owner can always say "not now" without opening
     * Details first. Start leads when the card offers work, Got it when it does not.
     */
    fun foot(open: Boolean, canStart: Boolean): List<Foot> = buildList {
        add(if (canStart) Foot.Start else Foot.GotIt)
        add(Foot.Details)
        if (open) {
            if (canStart) add(Foot.GotIt)
            add(Foot.Snooze)
        }
        add(Foot.Skip)
    }

    /** Rows shown on the closed card, as on an approval card. */
    const val CLOSED_ROWS = 3

    /**
     * Whether the slot is the brief's: connected, nothing else asks for attention, no reply is written or failed, and nothing is
     * typed. A brief takes the slot ahead of the "now" pills, which come back when there is none. An approval or a question never waits on it.
     */
    fun shows(state: ChatUiState, hasApproval: Boolean, hasProblemBar: Boolean): Boolean {
        if (state.brief == null && state.briefReceipt == null) return false
        if (!state.connected || hasApproval || hasProblemBar) return false
        if (state.offered != null || state.offerResult != null || state.localOffer != null) return false
        return !(state.live != null || state.failed || state.draft.isNotEmpty() || state.earlier)
    }
}
