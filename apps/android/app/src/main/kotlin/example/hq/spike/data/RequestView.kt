package example.hq.spike.data

import org.json.JSONObject

/** A request laid out to be read (`metadata.request`): who asks, and an email as an email. HQ builds it from the call itself. */
data class RequestView(
    val does: String,
    /** The connection asking; null for HQ itself. */
    val who: String? = null,
    val mail: RequestMail? = null,
    /** Every value of a call that is not an email. */
    val rows: List<HqClient.SummaryRow> = emptyList(),
    /** Files HQ itself says go with it; one with a path can be opened. */
    val files: List<RequestFile> = emptyList(),
    val notes: List<String> = emptyList(),
    /** The asking agent's own reason. */
    val why: String? = null,
)

data class RequestMail(
    /** `send`, `reply`, `forward` or `draft`. */
    val kind: String,
    val from: String?,
    val to: List<String>,
    val cc: List<String>,
    val bcc: List<String>,
    val subject: String?,
    val body: String,
    val formatted: Boolean,
    /** Files the call names that the mail service holds. */
    val attachments: List<String>,
    /** The mail a reply or a forward is about, when the call names one. */
    val original: RequestOriginal?,
    val quotesOriginal: Boolean,
    val addsSignature: Boolean,
    val sendAt: String?,
    val also: List<HqClient.SummaryRow>,
)

data class RequestOriginal(val from: String?, val subject: String?)

data class RequestFile(val name: String, val path: String?)

internal fun requestView(meta: JSONObject?): RequestView? {
    val r = meta?.optJSONObject("request") ?: return null
    val mail = r.optJSONObject("mail")?.let { m ->
        RequestMail(
            kind = m.optString("kind", "send"),
            from = m.text("from"),
            to = m.optJSONArray("to").strings(),
            cc = m.optJSONArray("cc").strings(),
            bcc = m.optJSONArray("bcc").strings(),
            subject = m.text("subject"),
            body = m.optString("body", ""),
            formatted = m.optBoolean("formatted", false),
            attachments = m.optJSONArray("attachments").strings(),
            original = m.optJSONObject("original")?.let { RequestOriginal(it.text("from"), it.text("subject")) },
            quotesOriginal = m.optBoolean("quotes_original", false),
            addsSignature = m.optBoolean("adds_signature", false),
            sendAt = m.text("send_at"),
            also = plainRows(m, "also"),
        )
    }
    return RequestView(
        does = r.optString("does", ""),
        who = r.text("who"),
        mail = mail,
        rows = plainRows(r, "rows"),
        files = r.optJSONArray("files").objects().map { RequestFile(it.optString("name", ""), it.text("path")) },
        notes = r.optJSONArray("notes").strings(),
        why = r.text("why"),
    )
}

private fun JSONObject.text(key: String): String? = if (isNull(key)) null else optString(key, "").ifBlank { null }

/** Every row, an empty value too: nothing of a request is left off its card. */
private fun plainRows(o: JSONObject, key: String): List<HqClient.SummaryRow> =
    o.optJSONArray(key).objects().map { HqClient.SummaryRow(it.optString("label", ""), it.optString("value", "")) }
