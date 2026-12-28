package example.hq.spike.ui.inbox

import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.platform.LocalContext

/**
 * Calls [onClosed] when the Inbox is left for good, so it next opens on its first screen. The tab lives in the view model,
 * which outlives the screen: without this, leaving it on the history made the next visit open there. A turn of the phone also
 * takes the screen out of the composition, and must not count: it comes straight back on the same tab.
 */
@Composable
fun NeedsTabOnClose(onClosed: () -> Unit) {
    val context = LocalContext.current
    val activity = remember(context) { activityOf(context) }
    val latest by rememberUpdatedState(onClosed)
    DisposableEffect(Unit) { onDispose { if (activity?.isChangingConfigurations != true) latest() } }
}

private fun activityOf(start: Context): Activity? = generateSequence(start) { (it as? ContextWrapper)?.baseContext }.firstOrNull { it is Activity } as? Activity
