package example.hq.spike.data

import java.net.URLEncoder
import org.json.JSONObject

// The secret-intake calls of [HqClient] (HQ-SECRET-001): metadata comes down, the typed values go up once, and no value is ever read back.

/** The inbox source of the item HQ pairs with a pending request; the card here replaces it, so the plain inbox card is dropped. */
const val SECRET_REQUEST_SOURCE = "secret-request"

/** What a delivery came to; the server sends these words, and anything else is read as expired. */
const val SECRET_DELIVERED = "delivered"
const val SECRET_CANCELLED = "cancelled"

data class SecretVar(val name: String, val label: String?, val optional: Boolean)

/** A request for values, as `GET /api/secrets/pending` describes it: where they go and what for, never a value. */
data class PendingSecret(
    val requestId: String,
    val threadId: String?,
    val host: String,
    val targetKind: String,
    val cwd: String,
    val envFile: String,
    val vars: List<SecretVar>,
    val reason: String,
    val expiresAt: String,
    /** "item: account" for each Lockbox item whose account name came with the request. */
    val accounts: List<String> = emptyList(),
)

/** The metadata-only answer to a fulfil or a cancel. [status] is delivered, cancelled or expired. */
data class SecretResolution(val status: String, val requestId: String, val varsDelivered: List<String>, val targetSummary: String)

suspend fun HqClient.pendingSecrets(): List<PendingSecret> =
    send(authed("/api/secrets/pending").build()) { text ->
        JSONObject(text).optJSONArray("requests").objects().map { r ->
            PendingSecret(
                requestId = r.getString("request_id"),
                threadId = r.optStringOrNull("thread_id"),
                host = r.optString("host", ""),
                targetKind = r.optString("target_kind", ""),
                cwd = r.optString("cwd", ""),
                envFile = r.optString("env_file", ""),
                vars = r.optJSONArray("vars").objects().map { v -> SecretVar(v.getString("name"), v.optStringOrNull("label"), v.optBoolean("optional", false)) },
                reason = r.optString("reason", ""),
                expiresAt = r.optString("expires_at", ""),
                accounts = r.optJSONObject("lockbox")?.let { l ->
                    (listOf(l) + l.optJSONArray("more").objects()).mapNotNull { i -> i.optStringOrNull("account")?.let { a -> "${i.optString("name")}: $a" } }
                }.orEmpty(),
            )
        }
    }

/** Sends the typed values to the target host once. 410 means the request is no longer active, 422 that the host refused the target. */
suspend fun HqClient.fulfillSecret(id: String, values: Map<String, String>): SecretResolution {
    val body = JSONObject().put("values", JSONObject(values))
    return send(authed("/api/secrets/fulfill/${URLEncoder.encode(id, "UTF-8")}").post(json(body)).build(), parse = ::parseSecretResolution)
}

suspend fun HqClient.cancelSecret(id: String): SecretResolution =
    send(authed("/api/secrets/cancel/${URLEncoder.encode(id, "UTF-8")}").post(HqClient.EMPTY_JSON).build(), parse = ::parseSecretResolution)

private fun parseSecretResolution(text: String): SecretResolution = JSONObject(text).let { o ->
    SecretResolution(o.getString("status"), o.getString("request_id"), o.optJSONArray("vars_delivered").strings(), o.optString("target_summary", ""))
}
