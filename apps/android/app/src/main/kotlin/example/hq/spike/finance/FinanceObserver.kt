package example.hq.spike.finance

import android.content.ContentResolver
import android.content.SharedPreferences
import android.database.ContentObserver
import android.os.Handler
import android.os.Looper
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.launch

/** Lives in the existing HQ process and coalesces changes even while an upload is in flight. */
internal class FinanceObserver(
    private val resolver: ContentResolver,
    prefs: FinancePrefs,
    private val importer: AutomaticFinanceImport,
    scope: CoroutineScope,
) {
    private val main = Handler(Looper.getMainLooper())
    private val pending = Channel<Unit>(Channel.CONFLATED)
    private val submit = Runnable { pending.trySend(Unit) }
    private var observing = false
    private val observer = object : ContentObserver(main) {
        override fun onChange(selfChange: Boolean) {
            if (importer.enabled()) schedule() else refresh()
        }
    }
    private val listener = SharedPreferences.OnSharedPreferenceChangeListener { _, _ ->
        if (!prefs.isAutoImportEnabled()) importer.clearPostedWindows()
        refresh()
    }

    init {
        prefs.observe(listener)
        scope.launch(Dispatchers.IO) { for (signal in pending) importer.run() }
        refresh()
    }

    fun refresh(catchUp: Boolean = false) {
        main.post { reconcile(catchUp) }
    }

    private fun reconcile(catchUp: Boolean) {
        if (!importer.enabled()) {
            if (observing) {
                importer.clearPostedWindows()
                resolver.unregisterContentObserver(observer)
            }
            observing = false
            main.removeCallbacks(submit)
            pending.tryReceive()
            return
        }
        if (observing) {
            if (catchUp) schedule()
            return
        }
        try {
            resolver.registerContentObserver(AndroidSmsReader.SMS_STORE_URI, true, observer)
        } catch (_: SecurityException) {
            return
        }
        observing = true
        schedule()
    }

    private fun schedule() {
        main.removeCallbacks(submit)
        main.postDelayed(submit, DEBOUNCE_MS)
    }

    private companion object {
        const val DEBOUNCE_MS = 1_000L
    }
}
