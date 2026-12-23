package example.hq.spike.finance

import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject

internal data class FinanceReviewRow(
    val key: String,
    val rev: String,
    val date: String,
    val time: String,
    val provider: String,
    val transactionId: String,
    val amount: String,
    val category: String,
    val flow: String,
) {
    fun confirmation(fields: FinanceReviewFields) = JSONObject()
        .put("key", key)
        .put("rev", rev)
        .put("status", "confirmed")
        .apply {
            if (fields.category != category) put("category", fields.category)
            if (fields.flow != flow) put("flow", fields.flow)
        }
}

internal data class FinanceReviewFields(val category: String, val flow: String) {
    fun validFor(row: FinanceReviewRow): Boolean =
        (flow == row.flow || flow in FinanceReview.flows) &&
            (category == row.category || validCategory(category))

    private fun validCategory(text: String): Boolean =
        text.codePointCount(0, text.length) in 1..MAX_CATEGORY_LENGTH &&
            text == text.trim() && !text.startsWith('=') && text.none { it.isISOControl() }

    private companion object {
        const val MAX_CATEGORY_LENGTH = 40
    }
}

internal enum class FinanceReviewResult { Applied, Stale, Missing, Ambiguous }

internal object FinanceReview {
    val flows = listOf("inflow", "outflow", "cashout", "loan_in", "loan_out")

    fun rows(body: JSONObject): List<FinanceReviewRow> {
        val rows = body.getJSONArray("rows")
        return List(rows.length()) { i ->
            val row = rows.getJSONObject(i)
            FinanceReviewRow(
                row.getString("key"), row.getString("rev"), row.getString("date"), row.getString("time"),
                row.getString("provider"), row.getString("txn_id"), row.getString("amount"),
                row.getString("category"), row.getString("flow"),
            )
        }
    }

    fun results(body: JSONObject, edits: JSONArray): List<FinanceReviewResult> {
        val results = body.getJSONArray("results")
        if (results.length() != edits.length()) throw JSONException("Wrong finance result count")
        return List(results.length()) { i ->
            val result = results.getJSONObject(i)
            if (result.getString("key") != edits.getJSONObject(i).getString("key")) {
                throw JSONException("Unexpected finance result key")
            }
            when (result.getString("result")) {
                "applied" -> FinanceReviewResult.Applied
                "stale" -> FinanceReviewResult.Stale
                "missing" -> FinanceReviewResult.Missing
                "ambiguous" -> FinanceReviewResult.Ambiguous
                else -> throw JSONException("Unknown finance result")
            }
        }
    }
}

internal object FinanceOriginalSms {
    // Match the same field HQ parses, so a phone number or an amount cannot stand in for the id.
    private val transactionId = Regex("""(?i)(?:transaction id|txn id|\bid)\s*:?\s*(\d{6,})""")

    fun find(inbox: SmsInbox, row: FinanceReviewRow): String? {
        if (row.transactionId.isBlank() || !inbox.hasPermission()) return null
        val senders = when (row.provider.lowercase()) {
            "mtn" -> FinanceLimits.ALLOWED_SENDERS.filter { it.startsWith("MTN") }
            "airtel" -> FinanceLimits.ALLOWED_SENDERS.filter { it.startsWith("Airtel", ignoreCase = true) }
            else -> return null
        }
        return inbox.scan(senders, 0L) { messages ->
            messages.firstOrNull { message ->
                senders.any { it.equals(message.sender, ignoreCase = true) } &&
                    !message.body.trimStart().startsWith("<#>") &&
                    transactionId.find(message.body)?.groupValues?.get(1) == row.transactionId
            }?.body
        }
    }
}
