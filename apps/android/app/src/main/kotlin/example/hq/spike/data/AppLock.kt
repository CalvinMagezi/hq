package example.hq.spike.data

import android.content.Context
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONObject
import java.io.IOException

/**
 * The app lock (docs/plans/one-assistant.md, Phase 1): one PIN that HQ asks for when the app opens and after a few minutes away.
 * HQ checks the PIN and counts wrong ones (`crates/hq-web/src/app_lock_api.rs`); the unlock it hands back rides on every request
 * in [HEADER], and only a request carrying it sees Private chats in search. The unlock lives in memory: a killed app asks again.
 */
object AppLock {
    const val HEADER = "X-HQ-Unlock"
    const val MIN_PIN = 4
    const val MAX_PIN = 8
    const val DEFAULT_AWAY_MINUTES = 5
    private const val PREFS = "app_lock"
    private const val KEY_SET = "set"

    /** The live unlock, or null while locked (or when no PIN is set). */
    @Volatile var token: String? = null

    data class Status(val set: Boolean, val waitSecs: Int, val unlocked: Boolean, val awayMinutes: Int)

    sealed interface Outcome {
        data object Open : Outcome
        data class Wrong(val triesLeft: Int, val waitSecs: Int) : Outcome
        data class Wait(val waitSecs: Int) : Outcome
        data object Unreachable : Outcome
    }

    /** Digits only, 4 to 8 of them: the rule HQ keeps. */
    fun validPin(pin: String): Boolean = pin.length in MIN_PIN..MAX_PIN && pin.all { it in '0'..'9' }

    /** True once the app was away long enough to ask again. */
    fun awayTooLong(stoppedAt: Long?, now: Long, awayMinutes: Int): Boolean = stoppedAt != null && now - stoppedAt >= awayMinutes * 60_000L

    fun status(o: JSONObject) = Status(
        set = o.optBoolean("set", false),
        waitSecs = o.optInt("wait_secs", 0).coerceAtLeast(0),
        unlocked = o.optBoolean("unlocked", false),
        awayMinutes = o.optInt("away_minutes", DEFAULT_AWAY_MINUTES),
    )

    /** What HQ's answer to a PIN means: 403 wrong, 429 still waiting, anything else could not be checked. */
    fun outcome(code: Int, body: String): Outcome {
        val o = runCatching { JSONObject(body) }.getOrNull() ?: JSONObject()
        return when (code) {
            403 -> Outcome.Wrong(o.optInt("tries_left", 0), o.optInt("wait_secs", 0))
            429 -> Outcome.Wait(o.optInt("wait_secs", 0))
            else -> Outcome.Unreachable
        }
    }

    /** Remembered so an app opened while HQ is still starting shows the lock straight away. Not a secret. */
    fun rememberSet(ctx: Context, set: Boolean) = ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putBoolean(KEY_SET, set).apply()

    fun wasSet(ctx: Context): Boolean = ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(KEY_SET, false)
}

private val JSON = "application/json".toMediaType()

suspend fun HqClient.lockStatus(): AppLock.Status = send(authed("/api/lock").build()) { AppLock.status(JSONObject(it)) }

/** Posts to a lock route and reads the answer itself: a refused PIN is an answer here, not a failure. */
private suspend fun HqClient.lockPost(path: String, body: JSONObject, onOk: (JSONObject) -> Unit): AppLock.Outcome = withContext(Dispatchers.IO) {
    try {
        http.newCall(authed(path).post(body.toString().toRequestBody(JSON)).build()).execute().use { r ->
            val text = r.body.string()
            if (r.isSuccessful) {
                onOk(runCatching { JSONObject(text) }.getOrNull() ?: JSONObject())
                AppLock.Outcome.Open
            } else AppLock.outcome(r.code, text)
        }
    } catch (e: IOException) {
        AppLock.Outcome.Unreachable
    }
}

private fun keep(o: JSONObject) {
    o.optString("unlock").ifBlank { null }?.let { AppLock.token = it }
}

suspend fun HqClient.unlock(pin: String): AppLock.Outcome = lockPost("/api/lock/unlock", JSONObject().put("pin", pin), ::keep)

/** Sets the PIN, or changes it when [current] is the one in use; this app stays unlocked. */
suspend fun HqClient.savePin(pin: String, current: String): AppLock.Outcome =
    lockPost("/api/lock/pin", JSONObject().put("pin", pin).put("current", current), ::keep)

suspend fun HqClient.removePin(current: String): AppLock.Outcome =
    lockPost("/api/lock/remove", JSONObject().put("current", current)) { AppLock.token = null }

/** Ends this app's unlock on HQ too, so it cannot be reused. */
suspend fun HqClient.endUnlock(token: String) {
    withContext(Dispatchers.IO) {
        runCatching { http.newCall(authed("/api/lock/lock").header(AppLock.HEADER, token).post(HqClient.EMPTY_JSON).build()).execute().close() }
    }
}
