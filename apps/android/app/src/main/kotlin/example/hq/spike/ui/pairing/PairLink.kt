package example.hq.spike.ui.pairing

/**
 * Reads a pairing link from the outside world: the stock camera, a browser, another app. A link
 * only ever names a screen to show. It is never acted on, because anyone can send one, and following
 * it would pair this phone with whoever made it (`docs/security/PAIRING.md`, section 10).
 */
object PairLink {
    private const val SCHEME = "hqpair"
    private const val ROUTE = "ticket"
    /** The same bound `hq` applies when it parses a link (`MAX_LINK_CHARS` in crates/hq-bridge/src/ticket.rs). */
    const val MAX_CHARS = 2000
    private const val MIN_BODY_CHARS = 16

    /** The link text if [text] looks like one of ours, else null. The ticket inside is checked by `hq`. */
    fun accept(text: String?): String? {
        val t = text?.trim() ?: return null
        if (t.length > MAX_CHARS) return null
        val prefix = "$SCHEME://$ROUTE/"
        if (!t.startsWith(prefix, ignoreCase = true)) return null
        val body = t.substring(prefix.length)
        return t.takeIf { body.length >= MIN_BODY_CHARS && body.all(::urlSafe) }
    }

    /**
     * True when [link] (already through [accept]) is a code that gives model access rather than one that pairs. Only
     * picks the screen to open: `hq` reads the ticket again and refuses a code used for the wrong purpose.
     */
    fun isGift(link: String): Boolean = ticket(link)?.optString("k") == GIFT_PURPOSE

    /**
     * True when [link] (already through [accept]) came from Add a phone: the phone that shows it will let this one show its HQ.
     * A hint only, read to pick a screen and a sentence; the other phone's own list is what gives access.
     */
    fun addsPhone(link: String): Boolean = ticket(link)?.optBoolean("show", false) == true

    /** The ticket's own fields, or null for a body that is not JSON. `hq` reads the ticket again and is the one that checks it. */
    private fun ticket(link: String): org.json.JSONObject? {
        val body = link.trim().substringAfter("://$ROUTE/", "")
        if (body.isEmpty()) return null
        return try {
            org.json.JSONObject(String(java.util.Base64.getUrlDecoder().decode(body.trimEnd('=')), Charsets.UTF_8))
        } catch (_: IllegalArgumentException) {
            null
        } catch (_: org.json.JSONException) {
            null
        }
    }

    private const val GIFT_PURPOSE = "provision"

    private fun urlSafe(c: Char) = c.isLetterOrDigit() && c.code < 128 || c == '-' || c == '_'

    /** Short enough to read aloud: the first eight characters of a device id. */
    fun shortId(id: String): String = id.take(SHORT_ID_CHARS)

    private const val SHORT_ID_CHARS = 8
}
