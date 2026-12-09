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
 * Calls [onClosed] when the Needs-you sheet goes away for good, so the next one opens on Needs. The tab lives in the view model,
 * which outlives the sheet: without this, leaving it on Updates or Tasks made "2 need you" open on that tab the next time.
 * A turn of the phone also takes the sheet out of the composition, and must not count: it comes straight back on the same tab.
 */
@Composable
fun NeedsTabOnClose(onClosed: () -> Unit) {
    val context = LocalContext.current
    val activity = remember(context) { activityOf(context) }
    val latest by rememberUpdatedState(onClosed)
    DisposableEffect(Unit) { onDispose { if (activity?.isChangingConfigurations != true) latest() } }
}

private fun activityOf(start: Context): Activity? = generateSequence(start) { (it as? ContextWrapper)?.baseContext }.firstOrNull { it is Activity } as? Activity
