package example.hq.spike.ui.shell

import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import android.os.Build
import android.view.Window
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.ui.platform.LocalContext
import java.util.WeakHashMap

/**
 * Hides other apps' floating windows while this is on the screen, so nothing can cover the words of a request, a pairing code or the PIN
 * pad and change what the owner thinks they are tapping. Android 12 and newer; the windows come back when it leaves.
 */
@Composable
internal fun HideOverlays() {
    val context = LocalContext.current
    DisposableEffect(context) {
        val window = context.activity()?.window
        window?.let(OverlayGuard::hold)
        onDispose { window?.let(OverlayGuard::release) }
    }
}

private fun Context.activity(): Activity? = generateSequence(this) { (it as? ContextWrapper)?.baseContext }.filterIsInstance<Activity>().firstOrNull()

/** Counts who asked, so two cards on one screen never undo each other. Main thread only: composition effects are the only callers. */
internal object OverlayGuard {
    private val holds = WeakHashMap<Window, Int>()

    fun hold(window: Window) {
        val n = holds[window] ?: 0
        holds[window] = n + 1
        if (n == 0) set(window, true)
    }

    fun release(window: Window) {
        val n = holds[window] ?: return
        if (n > 1) { holds[window] = n - 1; return }
        holds.remove(window)
        set(window, false)
    }

    fun held(window: Window): Boolean = holds.containsKey(window)

    /** A phone that refuses must still get its PIN pad and its requests, so a refusal is left at that. */
    private fun set(window: Window, hide: Boolean) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) runCatching { window.setHideOverlayWindows(hide) }
    }
}
