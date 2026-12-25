package example.hq.spike.watches

import org.json.JSONObject

/** One line of the Watches page: any watch HQ is keeping, whether HQ sees it or this phone does. */
data class WatchRow(
    val key: String,
    val title: String,
    val waitingFor: String,
    val open: Boolean,
    val onPhone: Boolean,
    val readsMessages: Boolean,
    val readsSms: Boolean,
    val fired: Int,
    val trouble: String?,
    val server: Boolean,
) {
    companion object {
        fun parse(body: String, server: Boolean): List<WatchRow> {
            val rows = JSONObject(body).optJSONArray("watches") ?: return emptyList()
            return (0 until rows.length()).mapNotNull { i ->
                val row = rows.optJSONObject(i) ?: return@mapNotNull null
                val id = row.optString("id").ifEmpty { return@mapNotNull null }
                val status = row.optString("status")
                val kind = row.optString("kind")
                WatchRow(
                    key = if (server) WatchRules.SERVER_PREFIX + id else id,
                    title = row.optString("title"),
                    waitingFor = row.optString("waiting_for"),
                    open = status == WatchRules.WAITING || status == WatchRules.WATCHING,
                    onPhone = row.optBoolean("on_phone"),
                    readsMessages = kind == "sms" || kind == "notification",
                    readsSms = kind == "sms",
                    fired = row.optInt("fired"),
                    trouble = if (row.isNull("trouble")) null else row.optString("trouble").ifEmpty { null },
                    server = server,
                )
            }
        }
    }
}
