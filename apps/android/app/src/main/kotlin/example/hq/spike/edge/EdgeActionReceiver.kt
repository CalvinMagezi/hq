package example.hq.spike.edge

import android.app.NotificationManager
import android.app.PendingIntent
import android.app.RemoteInput
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.Build
import androidx.core.app.NotificationCompat
import example.hq.spike.AlertPoster
import example.hq.spike.HubService
import example.hq.spike.Loopback
import example.hq.spike.R
import example.hq.spike.ServerProof
import java.io.IOException
import java.net.URL
import java.net.URLEncoder
import org.json.JSONObject

/**
 * Handles notification-shade quick actions for a running `hq-edge` session:
 * - [ACTION_STEER]: inline `RemoteInput` text reply -> `POST /api/harness-sessions/{id}/send`
 * - [ACTION_STOP]: stop worker -> `POST /api/harness-sessions/{id}/stop`
 *
 * Completion actions (`Review Diff`, `Open Chat`) open [example.hq.spike.ShellActivity] directly
 * and never auto-merge from the lock screen.
 */
class EdgeActionReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val action = intent.action ?: return
        val sessionId = intent.getStringExtra(EXTRA_SESSION_ID)?.takeIf { it.isNotBlank() } ?: return
        val steerText = if (action == ACTION_STEER) {
            RemoteInput.getResultsFromIntent(intent)?.getCharSequence(KEY_STEER_TEXT)?.toString()?.trim()
        } else {
            null
        }
        if (action == ACTION_STEER && steerText.isNullOrBlank()) return

        val pending = goAsync()
        Thread {
            try {
                val ok = when (action) {
                    ACTION_STEER -> dispatcher.steer(context, sessionId, steerText!!)
                    ACTION_STOP -> dispatcher.stop(context, sessionId)
                    else -> false
                }
                val messageRes = when {
                    !ok -> R.string.edge_action_failed
                    action == ACTION_STEER -> R.string.edge_steer_sent
                    else -> R.string.edge_stop_sent
                }
                val nm = context.getSystemService(NotificationManager::class.java)
                val feedback = NotificationCompat.Builder(context, AlertPoster.EDGE_PROGRESS)
                    .setSmallIcon(HubService.statIcon(context))
                    .setContentTitle(context.getString(messageRes))
                    .setContentIntent(AlertPoster.open(context, "hq://helpers/$sessionId"))
                    .setAutoCancel(true)
                    .setOnlyAlertOnce(true)
                if (ok) {
                    feedback.setTimeoutAfter(FEEDBACK_TIMEOUT_MS)
                } else if (action == ACTION_STEER) {
                    // The reply field is gone, so this is the only place the typed words still are.
                    val words = context.getString(R.string.ask_notice_you_wrote, steerText.orEmpty())
                    feedback.setContentText(words).setStyle(NotificationCompat.BigTextStyle().bigText(words))
                }
                nm?.notify(EdgeProgressNotification.feedbackId(sessionId), feedback.build())
                // Posting the live notification again ends the reply field's spinner.
                val liveId = EdgeProgressNotification.notificationId(sessionId)
                if (action == ACTION_STEER) {
                    nm?.activeNotifications?.firstOrNull { it.id == liveId }?.let { nm.notify(liveId, it.notification) }
                }
            } finally {
                pending?.finish()
            }
        }.start()
    }

    /** Seam for unit tests to verify `RemoteInput` steer and `Stop` dispatch without live sockets. */
    interface Dispatcher {
        fun steer(context: Context, sessionId: String, text: String): Boolean
        fun stop(context: Context, sessionId: String): Boolean
    }

    object LocalDaemonDispatcher : Dispatcher {
        override fun steer(context: Context, sessionId: String, text: String): Boolean =
            post(context, "/api/harness-sessions/${URLEncoder.encode(sessionId, "UTF-8")}/send", JSONObject().put("text", text))

        override fun stop(context: Context, sessionId: String): Boolean =
            post(context, "/api/harness-sessions/${URLEncoder.encode(sessionId, "UTF-8")}/stop", JSONObject())

        private fun post(context: Context, path: String, body: JSONObject): Boolean {
            return try {
                val base = "http://127.0.0.1:${HubService.PORT}"
                val token = HubService.token(context)
                if (!ServerProof.ensure(base, token)) return false
                val conn = Loopback.open(URL(base + path))
                try {
                    conn.requestMethod = "POST"
                    conn.connectTimeout = CONNECT_TIMEOUT_MS
                    conn.readTimeout = READ_TIMEOUT_MS
                    conn.instanceFollowRedirects = false
                    conn.doOutput = true
                    conn.setRequestProperty("Authorization", "Bearer $token")
                    conn.setRequestProperty("X-HQ-Client", "android")
                    conn.setRequestProperty("Content-Type", "application/json")
                    conn.outputStream.use { it.write(body.toString().toByteArray()) }
                    conn.responseCode in 200..299
                } finally {
                    conn.disconnect()
                }
            } catch (_: IOException) {
                false
            } catch (_: RuntimeException) {
                false
            }
        }
    }

    companion object {
        const val ACTION_STEER = "example.hq.spike.edge.ACTION_STEER"
        const val ACTION_STOP = "example.hq.spike.edge.ACTION_STOP"
        const val EXTRA_SESSION_ID = "edge_session_id"
        const val KEY_STEER_TEXT = "edge_steer_text"

        private const val CONNECT_TIMEOUT_MS = 2_000
        private const val READ_TIMEOUT_MS = 8_000
        private const val FEEDBACK_TIMEOUT_MS = 4_000L

        @Volatile
        internal var dispatcher: Dispatcher = LocalDaemonDispatcher

        fun steerIntent(context: Context, sessionId: String): PendingIntent {
            val intent = Intent(context, EdgeActionReceiver::class.java)
                .setAction(ACTION_STEER)
                .putExtra(EXTRA_SESSION_ID, sessionId)
            val mutableFlag = if (Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE else 0
            return PendingIntent.getBroadcast(
                context,
                ("steer:$sessionId").hashCode(),
                intent,
                mutableFlag or PendingIntent.FLAG_UPDATE_CURRENT,
            )
        }

        fun stopIntent(context: Context, sessionId: String): PendingIntent {
            val intent = Intent(context, EdgeActionReceiver::class.java)
                .setAction(ACTION_STOP)
                .putExtra(EXTRA_SESSION_ID, sessionId)
            return PendingIntent.getBroadcast(
                context,
                ("stop:$sessionId").hashCode(),
                intent,
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
        }
    }
}
