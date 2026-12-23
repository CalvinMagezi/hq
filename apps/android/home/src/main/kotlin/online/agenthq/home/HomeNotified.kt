package online.agenthq.home

import android.content.ContentResolver
import android.database.ContentObserver
import android.os.Handler
import android.os.Looper
import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import androidx.core.net.toUri
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.callbackFlow
import kotlinx.coroutines.flow.conflate
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.flowOn
import kotlinx.coroutines.flow.map

private const val NOTIFS_AUTHORITY = "online.agenthq.app.notifs"
private val DotRadius = 4.dp
private val DotRing = 1.5.dp

/** The packages with a notification waiting. */
internal val LocalNotified = compositionLocalOf { emptySet<String>() }

/**
 * Which apps have something waiting, from the counts the HQ app holds for this launcher. Package names
 * and numbers only, never words. Read when HQ says something changed, so nothing runs in between, and
 * empty unless the owner has given HQ notification access.
 */
internal fun ContentResolver.notifiedPackages(): Flow<Set<String>> = callbackFlow {
    val observer = object : ContentObserver(Handler(Looper.getMainLooper())) {
        override fun onChange(selfChange: Boolean) {
            trySend(Unit)
        }
    }
    // Fails when HQ is not installed; the next time home comes on screen it is tried again.
    val registered = runCatching {
        registerContentObserver("content://$NOTIFS_AUTHORITY".toUri(), true, observer)
    }.isSuccess
    trySend(Unit)
    awaitClose { if (registered) unregisterContentObserver(observer) }
}.conflate().map { waiting() }.distinctUntilChanged().flowOn(Dispatchers.IO)

private fun ContentResolver.waiting(): Set<String> = runCatching {
    query("content://$NOTIFS_AUTHORITY/counts".toUri(), null, null, null, null)?.use { cursor ->
        val name = cursor.getColumnIndexOrThrow("pkg")
        val count = cursor.getColumnIndexOrThrow("n")
        buildSet {
            while (cursor.moveToNext()) if (cursor.getInt(count) > 0) add(cursor.getString(name))
        }
    }
}.getOrNull().orEmpty()

/** An amber dot on the icon of an app with something waiting. A dot, never a count. */
@Composable
internal fun Modifier.notifiedDot(packageName: String): Modifier {
    if (packageName !in LocalNotified.current) return this
    val waiting = stringResource(R.string.app_has_notifications)
    return semantics { stateDescription = waiting }.drawWithContent {
        drawContent()
        val radius = DotRadius.toPx()
        val at = Offset(size.width - radius, radius)
        drawCircle(Tokens.Ground, radius + DotRing.toPx(), at)
        drawCircle(Tokens.Waiting, radius, at)
    }
}
