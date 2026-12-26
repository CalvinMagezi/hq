package example.hq.spike.control

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.graphics.drawable.Icon
import example.hq.spike.AlertPoster
import example.hq.spike.HubService
import example.hq.spike.R

/**
 * The HQ is acting notice. It is on screen for as long as any action runs, and its Stop works from the shade and the lock
 * screen without opening the app. It carries no text from the action: the same two sentences, whatever HQ is doing.
 */
object ControlChip {
    private const val CHANNEL = "control_acting"
    private const val ID = 7_100_001
    internal const val ACTION_STOP = "example.hq.spike.control.STOP"

    /** Whether the notice can be seen: notices are on for the app and the channel is not switched off. */
    fun canShow(c: Context): Boolean {
        val nm = c.getSystemService(NotificationManager::class.java) ?: return false
        if (!nm.areNotificationsEnabled()) return false
        val channel = nm.getNotificationChannel(CHANNEL)
        return channel == null || channel.importance != NotificationManager.IMPORTANCE_NONE
    }

    /** Shows the notice while [s] has an action running and removes it when none is. */
    fun sync(c: Context, s: ControlState) {
        val nm = c.getSystemService(NotificationManager::class.java) ?: return
        if (!s.isActing) { nm.cancel(ID); return }
        nm.createNotificationChannel(NotificationChannel(CHANNEL, c.getString(R.string.control_channel_name), NotificationManager.IMPORTANCE_LOW))
        val stop = PendingIntent.getBroadcast(
            c, 0, Intent(ACTION_STOP).setPackage(c.packageName), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val action = Notification.Action.Builder(Icon.createWithResource(c, HubService.statIcon(c)), c.getString(R.string.control_acting_stop), stop).build()
        val n = Notification.Builder(c, CHANNEL)
            .setSmallIcon(HubService.statIcon(c))
            .setContentTitle(c.getString(R.string.control_acting_title))
            .setContentText(c.getString(R.string.control_acting_text))
            .setOngoing(true)
            // A tap goes to the switches that say what HQ may do on this phone.
            .setContentIntent(AlertPoster.open(c, "hq://settings/privacy"))
            .setVisibility(Notification.VISIBILITY_PUBLIC)
            .addAction(action)
            .build()
        nm.notify(ID, n)
    }
}

/** The Stop button on the notice. Not exported: only this app's own notice can send it. */
class ControlStopReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != ControlChip.ACTION_STOP) return
        PhoneControl.attach(context)
        PhoneControl.stop(context)
    }
}

/**
 * The Stop on the HQ home screen's "HQ is acting" chip. Exported, behind the same signature permission as answering an
 * approval, so only an app signed with our key can send it. It can only take authority away.
 */
class HomeStopReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != ACTION) return
        PhoneControl.attach(context)
        PhoneControl.stop(context)
    }

    private companion object { const val ACTION = "online.agenthq.app.action.CONTROL_STOP" }
}
