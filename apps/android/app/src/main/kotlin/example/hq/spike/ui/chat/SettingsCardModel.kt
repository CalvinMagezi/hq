package example.hq.spike.ui.chat

import java.net.URLEncoder
import org.json.JSONArray
import org.json.JSONObject

/** One choice of a [CardControl.Choice] row: [value] is what a tap sends back. */
data class CardChoice(val value: String, val label: String)

/** How a settings card row is drawn. HQ decides it; the app only draws what it names. */
sealed interface CardControl {
    data object Switch : CardControl
    data class Choice(val options: List<CardChoice>) : CardControl
    data class Stepper(val min: Int, val max: Int, val step: Int, val unit: String) : CardControl
}

/** One setting on a card: [value] is a Boolean, a String or an Int, read by HQ when the card was asked for. */
data class CardRow(val key: String, val label: String, val detail: String?, val control: CardControl, val value: Any?)

/** A settings card as `GET /api/settings/cards/{id}` describes it. [more] is the Settings page for everything the card leaves out. */
data class SettingsCard(val id: String, val title: String, val rows: List<CardRow>, val note: String?, val more: String)

/** What puts a change back: the same row, the old value, and what the row must still read for it to apply. */
data class CardUndo(val key: String, val value: Any?, val expect: Any?)

/** HQ's answer to a tap: the card again, the one line it collapses to, and an Undo when there is one. */
data class CardApplied(val card: SettingsCard, val summary: String, val undo: CardUndo?)

/**
 * Settings in chat (docs/SETTINGS_CARDS.md). A reply names its cards by id (`meta.settings_cards`); everything else on a card, its
 * rows, its choices and its values, comes from HQ when the card is drawn, so nothing a model wrote can reach a button.
 */
object SettingsCards {
    /** Most cards one reply draws; HQ sends at most this many, and the app does not trust that. */
    const val MAX_PER_REPLY = 3

    /** What each card last showed. A card is read again when it is drawn, but not within 20 seconds of the last read. */
    val known = RowCache<SettingsCard>(ttlMs = 20_000L)
    private const val MAX_ROWS = 24
    private const val MAX_OPTIONS = 8
    private val ID = Regex("[a-z][a-z_]{0,31}")

    /** The ids of `meta.settings_cards`: short lowercase names only, no repeats, at most [MAX_PER_REPLY]. */
    fun idsFrom(a: JSONArray?): List<String> {
        if (a == null) return emptyList()
        return (0 until a.length()).mapNotNull { i -> (a.opt(i) as? String)?.takeIf { ID.matches(it) } }.distinct().take(MAX_PER_REPLY)
    }

    /** The route that describes a card and changes one of its rows. */
    fun path(id: String): String = "/api/settings/cards/" + URLEncoder.encode(id, "UTF-8")

    /** A tap's request. [expect] is what the card believed the row held; a row that has moved on refuses the change. */
    fun changeBody(key: String, value: Any?, expect: Any?): JSONObject {
        val body = JSONObject().put("key", key).put("value", value)
        if (expect != null) body.put("expect", expect)
        return body
    }

    fun parse(o: JSONObject?): SettingsCard? {
        if (o == null) return null
        val id = o.optString("id").takeIf { ID.matches(it) } ?: return null
        val rows = o.optJSONArray("rows") ?: return null
        val parsed = (0 until minOf(rows.length(), MAX_ROWS)).mapNotNull { rows.optJSONObject(it)?.let(::row) }
        val note = o.optString("note", "").ifBlank { null }
        // A card with nothing to set can still have something to say (the spending card with no limit set).
        if (parsed.isEmpty() && note == null) return null
        return SettingsCard(id, o.optString("title", id), parsed, note, o.optString("more", ""))
    }

    fun parseApplied(o: JSONObject): CardApplied? {
        val card = parse(o.optJSONObject("card")) ?: return null
        val undo = o.optJSONObject("undo")?.let { u ->
            val key = u.optString("key").ifBlank { null } ?: return@let null
            CardUndo(key, plain(u.opt("value")), plain(u.opt("expect")))
        }
        return CardApplied(card, o.optString("summary", card.title), undo)
    }

    private fun row(o: JSONObject): CardRow? {
        val key = o.optString("key").ifBlank { null } ?: return null
        val label = o.optString("label").ifBlank { null } ?: return null
        val control = control(o.optJSONObject("control")) ?: return null
        return CardRow(key, label, o.optString("detail", "").ifBlank { null }, control, plain(o.opt("value")))
    }

    private fun control(o: JSONObject?): CardControl? = if (o == null) null else when (o.optString("type")) {
        "switch" -> CardControl.Switch
        "choice" -> {
            val a = o.optJSONArray("options")
            val options = if (a == null) emptyList() else (0 until minOf(a.length(), MAX_OPTIONS)).mapNotNull { i ->
                a.optJSONObject(i)?.let { c -> c.optString("value").ifBlank { null }?.let { v -> CardChoice(v, c.optString("label", v)) } }
            }
            if (options.isEmpty()) null else CardControl.Choice(options)
        }
        "stepper" -> {
            val min = o.optInt("min", 0)
            val max = o.optInt("max", min)
            if (max < min) null else CardControl.Stepper(min, max, o.optInt("step", 1).coerceAtLeast(1), o.optString("unit", ""))
        }
        else -> null
    }

    /** A JSON value as the app keeps it: a Boolean, a whole number or a String; anything else is no value. */
    private fun plain(v: Any?): Any? = when (v) {
        is Boolean, is String -> v
        is Number -> v.toInt()
        else -> null
    }

    /** The value one tap on Less or More moves a stepper to; it stops at the ends instead of going past them. */
    fun stepped(c: CardControl.Stepper, now: Int, up: Boolean): Int = (if (up) now + c.step else now - c.step).coerceIn(c.min, c.max)

    /** Whether a stepper can still move in a direction, so the button can be dimmed at the end. */
    fun canStep(c: CardControl.Stepper, now: Int, up: Boolean): Boolean = stepped(c, now, up) != now

    /** Whether a link is one the card may open: a Settings page, nothing else. */
    fun openable(link: String): Boolean = link.startsWith("hq://settings/")

    /** A card with more than one row stays open after a change, so a few can be set one after the other; a single row collapses to its line. */
    fun staysOpen(card: SettingsCard): Boolean = card.rows.size > 1
}
