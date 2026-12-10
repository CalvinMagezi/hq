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

    @Volatile private var live: String? = null
    private val tokenListeners = java.util.concurrent.CopyOnWriteArrayList<() -> Unit>()

    /** The live unlock, or null while locked (or when no PIN is set). A change tells the chat socket at once. */
    var token: String?
        get() = live
        set(value) {
            if (live == value) return
            live = value
            tokenListeners.forEach { it() }
        }

    fun onTokenChange(listener: () -> Unit) { tokenListeners += listener }

    /** The chat socket's frame carrying this unlock; with no token it locks the socket again. */
    fun unlockFrame(token: String? = this.token): JSONObject =
        JSONObject().put("type", "unlock").apply { if (token != null) put("token", token) }

    /** Set by the shell: shows the lock screen. Called from any thread. */
    @Volatile var onLocked: (() -> Unit)? = null

    /** HQ answered 423 (a Private chat while its unlock has ended): forget the unlock and lock. */
    fun locked() {
        token = null
        onLocked?.invoke()
    }

    /** A frame from the chat socket saying a message to a Private chat was refused because the app is locked. */
    fun isLockedRefusal(frame: String): Boolean =
        frame.contains("\"chat_rejected\"") && runCatching { JSONObject(frame).optBoolean("locked", false) }.getOrDefault(false)

    /** [reset]: a phone's screen lock can reset this PIN (it gave HQ a key when the PIN was set). */
    data class Status(val set: Boolean, val waitSecs: Int, val unlocked: Boolean, val awayMinutes: Int, val reset: Boolean = false)

    sealed interface Outcome {
        data object Open : Outcome
        data class Wrong(val triesLeft: Int, val waitSecs: Int) : Outcome
        data class Wait(val waitSecs: Int) : Outcome
        data object Unreachable : Outcome
    }

    /** Digits only, 4 to 8 of them: the rule HQ keeps. */
    fun validPin(pin: String): Boolean = pin.length in MIN_PIN..MAX_PIN && pin.all { it in '0'..'9' }

    /** When the shell last went out of sight, or null while it is in front. Read by the sheets that open over other apps (the voice sheet). */
    @Volatile var leftAt: Long? = null

    /** The minutes away after which HQ asks for the PIN again, as the shell last heard them from HQ. */
    @Volatile var awayMinutes: Int = DEFAULT_AWAY_MINUTES

    /**
     * Whether a sheet that shows HQ's replies may open now: no PIN is set, or this app holds a live unlock and has not been away
     * long enough for the shell to ask again. A sheet that cannot open sends the owner to the shell, which shows the lock.
     */
    fun mayOpenSheet(pinSet: Boolean, unlocked: Boolean, leftAt: Long?, now: Long, awayMinutes: Int): Boolean =
        !pinSet || (unlocked && !awayTooLong(leftAt, now, awayMinutes))

    /** True once the app was away long enough to ask again. */
    fun awayTooLong(stoppedAt: Long?, now: Long, awayMinutes: Int): Boolean = stoppedAt != null && now - stoppedAt >= awayMinutes * 60_000L

    fun status(o: JSONObject) = Status(
        set = o.optBoolean("set", false),
        waitSecs = o.optInt("wait_secs", 0).coerceAtLeast(0),
        unlocked = o.optBoolean("unlocked", false),
        awayMinutes = o.optInt("away_minutes", DEFAULT_AWAY_MINUTES),
        reset = o.optBoolean("reset", false),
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

/**
 * Sets the PIN, or changes it when [current] is the one in use; this app stays unlocked. [resetKey] is this phone's
 * reset key ([ResetKey.make]), so the phone's own screen lock can reset a forgotten PIN; null keeps the one HQ has.
 */
suspend fun HqClient.savePin(pin: String, current: String, resetKey: String? = null): AppLock.Outcome =
    lockPost("/api/lock/pin", JSONObject().put("pin", pin).put("current", current).apply { if (resetKey != null) put("reset_key", resetKey) }, ::keep)

/** A one-time value for this phone to sign, or null when HQ holds no reset key or could not be reached. */
suspend fun HqClient.resetChallenge(): String? = withContext(Dispatchers.IO) {
    runCatching {
        http.newCall(authed("/api/lock/reset/challenge").post(HqClient.EMPTY_JSON).build()).execute().use { r ->
            if (r.isSuccessful) JSONObject(r.body.string()).optString("challenge").ifBlank { null } else null
        }
    }.getOrNull()
}

/** Sets a new PIN with [signature] over [challenge] from this phone's reset key. HQ unlocks this app on success. */
suspend fun HqClient.resetPin(challenge: String, signature: String, pin: String): AppLock.Outcome =
    lockPost("/api/lock/reset", JSONObject().put("challenge", challenge).put("signature", signature).put("pin", pin), ::keep)

suspend fun HqClient.removePin(current: String): AppLock.Outcome =
    lockPost("/api/lock/remove", JSONObject().put("current", current)) { AppLock.token = null }

/** Ends this app's unlock on HQ too, so it cannot be reused. */
suspend fun HqClient.endUnlock(token: String) {
    withContext(Dispatchers.IO) {
        runCatching { http.newCall(authed("/api/lock/lock").header(AppLock.HEADER, token).post(HqClient.EMPTY_JSON).build()).execute().close() }
    }
}
