package example.hq.spike.watches

import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.os.Build
import example.hq.spike.AlertPoster
import example.hq.spike.HubService
import example.hq.spike.R

/** The two notices a phone watch posts: the ask to turn it on, and what happened. Both are made and shown on this phone. */
internal object WatchNotices {
    const val ACTION_ARM = "online.agenthq.app.action.WATCH_ARM"
    const val EXTRA_KEY = "watch"
    const val EXTRA_SPEC = "rule"
    private const val ASK = "watch-ask"
    private const val FIRED = "watch"
    private const val LINK = "hq://settings/watches"
    private const val MAX_DETAIL = 300

    private fun manager(c: Context) = c.getSystemService(NotificationManager::class.java)

    /** "Turn on a watch?" with a button. The button carries the rule it was shown for, and on a locked phone it asks to unlock first. */
    fun askToTurnOn(c: Context, w: PhoneWatch) {
        val intent = Intent(c, WatchArmReceiver::class.java).setAction(ACTION_ARM).putExtra(EXTRA_KEY, w.key).putExtra(EXTRA_SPEC, w.spec)
        val arm = PendingIntent.getBroadcast(c, w.key.hashCode(), intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        val button = Notification.Action.Builder(null, c.getString(R.string.watches_turn_on), arm)
        if (Build.VERSION.SDK_INT >= 31) button.setAuthenticationRequired(true)
        val body = c.getString(R.string.watch_turn_on_body, w.title, w.waitingFor)
        val title = c.getString(R.string.watch_turn_on_title)
        manager(c).notify(ASK, w.key.hashCode(), builder(c, title, body, hiddenTitle = title).addAction(button.build()).build())
    }

    /** [detail] is what the phone saw, which may be a message's words: hidden on a locked phone, and never sent anywhere. */
    fun happened(c: Context, w: PhoneWatch, detail: String) {
        manager(c).notify(FIRED, w.key.hashCode(), builder(c, w.title, detail.take(MAX_DETAIL)).build())
    }

    fun withdrawAsk(c: Context, key: String) = manager(c).cancel(ASK, key.hashCode())

    /** [hiddenTitle] is what a locked phone says when the owner hides sensitive content: it must not say that a watch happened when one only asks to start. */
    private fun builder(c: Context, title: String, body: String, hiddenTitle: String = c.getString(R.string.watch_fired_public)): Notification.Builder {
        val hidden = Notification.Builder(c, AlertPoster.WATCHES).setSmallIcon(HubService.statIcon(c)).setContentTitle(hiddenTitle).build()
        return Notification.Builder(c, AlertPoster.WATCHES).setSmallIcon(HubService.statIcon(c)).setContentTitle(title).setContentText(body)
            .setStyle(Notification.BigTextStyle().bigText(body)).setContentIntent(AlertPoster.open(c, LINK)).setAutoCancel(true)
            .setVisibility(Notification.VISIBILITY_PRIVATE).setPublicVersion(hidden)
    }
}
