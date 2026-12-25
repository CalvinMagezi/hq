package example.hq.spike.watches

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

/** The tap on "Turn on" in the notice. Not exported: only this app's own notification reaches it. */
class WatchArmReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != WatchNotices.ACTION_ARM) return
        val key = intent.getStringExtra(WatchNotices.EXTRA_KEY) ?: return
        val spec = intent.getStringExtra(WatchNotices.EXTRA_SPEC) ?: return
        Watches.turnOn(context.applicationContext, key, spec)
    }
}
