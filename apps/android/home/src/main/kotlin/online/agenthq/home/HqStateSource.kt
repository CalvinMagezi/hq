package online.agenthq.home

import android.content.Context
import android.content.pm.PackageManager
import android.database.ContentObserver
import android.os.Handler
import android.os.Looper
import androidx.core.net.toUri
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.buffer
import kotlinx.coroutines.flow.callbackFlow
import kotlinx.coroutines.flow.transformLatest
import kotlinx.coroutines.withContext

private const val RECHECK_INTERVAL_MS = 60_000L
private const val STATE_AUTHORITY = "online.agenthq.app.state"
private const val READ_STATE = "online.agenthq.app.permission.READ_STATE"
private val StateRoot = "content://$STATE_AUTHORITY".toUri()
private val StateUri = StateRoot.buildUpon().appendPath("state").build()
private const val JSON_COLUMN = "json"

internal class HqStateSource(private val context: Context) {
    private val resolver = context.contentResolver

    @OptIn(kotlinx.coroutines.ExperimentalCoroutinesApi::class)
    val states = callbackFlow {
        val observer = object : ContentObserver(Handler(Looper.getMainLooper())) {
            override fun onChange(selfChange: Boolean) {
                trySend(Unit)
            }
        }
        val registered = runCatching { resolver.registerContentObserver(StateRoot, true, observer) }.isSuccess
        trySend(Unit)
        awaitClose {
            if (registered) runCatching { resolver.unregisterContentObserver(observer) }
        }
    }.buffer(Channel.CONFLATED).transformLatest {
        val state = withContext(Dispatchers.IO) { read() }
        emit(state)
        if (state == null) return@transformLatest

        while (!state.isStale(System.currentTimeMillis())) {
            val now = System.currentTimeMillis()
            val age = (now - state.updatedAt).coerceAtLeast(0)
            delay((TEN_MINUTES_MS - age + 1).coerceIn(1, RECHECK_INTERVAL_MS))
        }
        emit(null)
    }

    private fun read(): HqState? = runCatching {
        if (context.checkSelfPermission(READ_STATE) != PackageManager.PERMISSION_GRANTED) return null
        val provider = context.packageManager.resolveContentProvider(STATE_AUTHORITY, 0)
        if (provider?.packageName != HQ_PACKAGE) return null
        resolver.query(StateUri, arrayOf(JSON_COLUMN), null, null, null)?.use { cursor ->
            if (!cursor.moveToFirst()) return@use null
            HqState.parse(cursor.getString(cursor.getColumnIndexOrThrow(JSON_COLUMN)), System.currentTimeMillis())
        }
    }.getOrNull()
}
