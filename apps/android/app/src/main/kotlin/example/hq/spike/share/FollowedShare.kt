package example.hq.spike.share

import android.content.Context
import example.hq.spike.bridge.BridgeSupervisor
import example.hq.spike.bridge.FollowSession
import example.hq.spike.data.ChatEvent
import example.hq.spike.data.HqClient
import example.hq.spike.data.HqServices
import java.io.IOException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.delay
import kotlinx.coroutines.withTimeoutOrNull
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import org.json.JSONObject

/**
 * Sharing while this device shows another device's HQ: what is shared goes to that HQ, the one on the screen. It is sent while
 * the sheet waits, not queued, so the sheet only says it went once that HQ has it. Nothing falls back to this device's own HQ.
 */
internal object FollowedShare {
    private const val LINK_WAIT_MS = 15_000L
    private const val ANSWER_WAIT_MS = 20_000L
    private const val POLL_MS = 250L
    /** Still no sign-in after this long, the other device is asked again. */
    private const val ASK_AGAIN_MS = 3_000L
    private const val CLOSE_NORMAL = 1000

    sealed interface Sent {
        data object Delivered : Sent
        /** A reply is running there and this message cannot join it. */
        data object Busy : Sent
        data class Refused(val why: String) : Sent
        data object Unreachable : Sent
    }

    /**
     * A client for the HQ of [hq], waiting a moment for the link: a share can be what starts this app. Null when it does not
     * come up, or when this device stopped showing that HQ. Uploads need no overall time limit, so it sets none.
     */
    suspend fun client(c: Context, hq: String): HqClient? {
        val app = c.applicationContext
        HqServices.ensureHubRunning(app)
        return withTimeoutOrNull(LINK_WAIT_MS) {
            var waited = 0L
            while (BridgeSupervisor.followTarget(app) == hq) {
                val origin = FollowSession.origin()
                val token = FollowSession.token()
                if (origin != null && token != null) return@withTimeoutOrNull HqClient(token = { token }, base = origin)
                if (waited == ASK_AGAIN_MS) BridgeSupervisor.startFollowing(app, hq, BridgeSupervisor.FOLLOW_WAIT_SECS)
                delay(POLL_MS)
                waited += POLL_MS
            }
            null
        }
    }

    /** Sends one chat [frame] on a socket of its own and waits for HQ to say what became of the message [clientId]. */
    suspend fun send(client: HqClient, frame: JSONObject, clientId: String, waitMs: Long = ANSWER_WAIT_MS): Sent {
        val answer = CompletableDeferred<Sent>()
        var socket: WebSocket? = null
        return try {
            withTimeoutOrNull(waitMs) {
                socket = client.openSocket(client.wsTicket(), object : WebSocketListener() {
                    override fun onOpen(webSocket: WebSocket, response: Response) {
                        if (!webSocket.send(frame.toString())) answer.complete(Sent.Unreachable)
                    }

                    override fun onMessage(webSocket: WebSocket, text: String) {
                        ChatEvent.parse(text)?.let { outcome(it, clientId) }?.let { answer.complete(it) }
                    }

                    override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                        answer.complete(Sent.Unreachable)
                    }

                    override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                        answer.complete(Sent.Unreachable)
                    }
                })
                answer.await()
            } ?: Sent.Unreachable
        } catch (e: IOException) {
            Sent.Unreachable
        } finally {
            socket?.close(CLOSE_NORMAL, null)
        }
    }

    /** What [event] says about the message [clientId], or null when it is about something else. */
    fun outcome(event: ChatEvent, clientId: String): Sent? = when (event) {
        is ChatEvent.TurnStart -> Sent.Delivered.takeIf { event.clientId == clientId }
        is ChatEvent.SteerAccepted -> Sent.Delivered.takeIf { event.clientId == clientId }
        is ChatEvent.StreamUpdate -> Sent.Delivered.takeIf { event.clientId == clientId }
        // HQ already has it: an earlier try got through and only its answer was lost.
        is ChatEvent.Duplicate -> Sent.Delivered.takeIf { event.clientId == clientId }
        is ChatEvent.Rejected -> if (event.clientId != clientId) null else if (event.running) Sent.Busy else Sent.Refused(event.reason)
        else -> null
    }
}
