package example.hq.spike.bridge

import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import example.hq.spike.AlertPoster
import example.hq.spike.NoticeIds
import example.hq.spike.ui.pairing.PairingActivity

/**
 * A device that asks to pair waits two minutes for its digits, and the owner has often left the screen to send the code. So
 * the request is also a notice: it opens the digits field, and goes when the request is answered or runs out.
 */
object PairRequestNotice {
    private const val NAME_MAX = 40
    private const val MS_PER_SEC = 1_000L

    /** The pairing screen is in front, where the request shows by itself. */
    @Volatile var screenVisible = false

    fun on(context: Context, event: BridgeEvent) {
        when (event) {
            is BridgeEvent.Request -> if (!screenVisible) post(context, event.name, event.windowSecs)
            is BridgeEvent.Decision, is BridgeEvent.TicketClosed, is BridgeEvent.Bye -> clear(context)
            else -> {}
        }
    }

    fun title(name: String): String =
        "“${name.filterNot(Char::isISOControl).trim().take(NAME_MAX).ifBlank { "A device" }}” wants to pair"

    const val BODY = "Tap and type the six digits it shows. If you did not ask for this, ignore it."

    fun post(context: Context, name: String, windowSecs: Int) {
        val manager = context.getSystemService(NotificationManager::class.java)
        AlertPoster.channels(context).forEach(manager::createNotificationChannel)
        val intent = Intent(context, PairingActivity::class.java)
            .putExtra(PairingActivity.EXTRA_SCREEN, PairingActivity.SCREEN_REQUEST)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        val tap = PendingIntent.getActivity(context, NoticeIds.PAIR_REQUEST, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        val notice = Notification.Builder(context, AlertPoster.NEEDS)
            .setSmallIcon(example.hq.spike.HubService.statIcon(context))
            .setContentTitle(title(name)).setContentText(BODY).setStyle(Notification.BigTextStyle().bigText(BODY))
            .setContentIntent(tap).setAutoCancel(true).setVisibility(Notification.VISIBILITY_PRIVATE)
            .setTimeoutAfter(windowSecs * MS_PER_SEC)
            .build()
        manager.notify(NoticeIds.PAIR_REQUEST, notice)
    }

    fun clear(context: Context) = context.getSystemService(NotificationManager::class.java).cancel(NoticeIds.PAIR_REQUEST)
}
