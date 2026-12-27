package online.agenthq.home

import android.content.Context
import android.content.pm.PackageManager
import android.database.ContentObserver
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import androidx.core.net.toUri
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.buffer
import kotlinx.coroutines.flow.callbackFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.transformLatest
import kotlinx.coroutines.withContext

private const val LIVE_RECHECK_MS = 60_000L
private const val RETRY_MS = 3_000L
private const val QUICK_RETRIES = 20
private const val SLOW_RETRY_MS = 30_000L
private const val STATE_AUTHORITY = "online.agenthq.app.state"
private const val READ_STATE = "online.agenthq.app.permission.READ_STATE"
private val StateRoot = "content://$STATE_AUTHORITY".toUri()
private val StateUri = StateRoot.buildUpon().appendPath("state").build()

/** Asks HQ to look again now as well as answering. An HQ too old to know the word ignores it. */
private val FreshStateUri = StateUri.buildUpon().appendQueryParameter("fresh", "1").build()
private const val JSON_COLUMN = "json"

internal class HqStateSource(private val context: Context) {
    private val resolver = context.contentResolver
    private val cache = HqStateCache(context.filesDir)

    @Volatile private var last: HqState? = null

    /** When home came on screen, or HQ was last heard from while it was: a wait is counted from here. */
    @Volatile private var heardAt = 0L

    /** What to draw before HQ has been asked, so the first frame is not empty. */
    fun initial(): HqFeed {
        last = cache.load()
        return hqFeed(installed(), null, last, System.currentTimeMillis()).asRemembered().settled(0)
    }

    /** A remembered answer that is still recent is not yet known to be out of reach. */
    private fun HqFeed.asRemembered(): HqFeed =
        if (state?.isLive(System.currentTimeMillis()) == true) copy(phase = HqPhase.Live) else this

    @OptIn(kotlinx.coroutines.ExperimentalCoroutinesApi::class)
    val feeds = callbackFlow {
        val observer = object : ContentObserver(Handler(Looper.getMainLooper())) {
            override fun onChange(selfChange: Boolean) {
                trySend(false)
            }
        }
        // Registering fails while HQ is being installed, so it is tried again with each retry below.
        var registered = false
        val register = {
            if (!registered) registered = runCatching { resolver.registerContentObserver(StateRoot, true, observer) }.isSuccess
        }
        register()
        heardAt = SystemClock.elapsedRealtime()
        trySend(true)
        awaitClose {
            if (registered) runCatching { resolver.unregisterContentObserver(observer) }
        }
    }.buffer(Channel.CONFLATED).transformLatest { opened ->
        var fresh = opened
        var retries = 0
        while (true) {
            val feed = withContext(Dispatchers.IO) { look(fresh) }
            emit(feed)
            if (feed.phase == HqPhase.Live) {
                fresh = false
                retries = 0
                delay(LIVE_RECHECK_MS)
            } else {
                // Nothing announces that HQ is back after an update, so the launcher asks while it is on screen.
                fresh = true
                delay(if (retries++ < QUICK_RETRIES) RETRY_MS else SLOW_RETRY_MS)
            }
        }
    }.distinctUntilChanged()

    private fun look(fresh: Boolean): HqFeed {
        val installed = installed()
        if (!installed) {
            last = null
            cache.clear()
            return HqFeed()
        }
        val json = read(fresh)
        val state = HqState.parse(json)
        val now = System.currentTimeMillis()
        if (json != null && state != null && state.isLive(now) && state != last) {
            last = state
            cache.save(json)
        }
        val feed = hqFeed(true, state, last, now)
        val elapsed = SystemClock.elapsedRealtime()
        if (feed.phase == HqPhase.Live) heardAt = elapsed
        return feed.settled(elapsed - heardAt)
    }

    private fun installed(): Boolean = runCatching {
        context.packageManager.getPackageInfo(HQ_PACKAGE, 0)
        context.checkSelfPermission(READ_STATE) == PackageManager.PERMISSION_GRANTED
    }.getOrDefault(false)

    private fun read(fresh: Boolean): String? = runCatching {
        val provider = context.packageManager.resolveContentProvider(STATE_AUTHORITY, 0)
        if (provider?.packageName != HQ_PACKAGE) return null
        resolver.query(if (fresh) FreshStateUri else StateUri, arrayOf(JSON_COLUMN), null, null, null)?.use { cursor ->
            if (!cursor.moveToFirst()) return@use null
            cursor.getString(cursor.getColumnIndexOrThrow(JSON_COLUMN))
        }
    }.getOrNull()
}
