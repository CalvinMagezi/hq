package example.hq.spike

import android.content.Context
import android.os.SystemClock
import android.util.Log
import example.hq.spike.measure.Counters
import example.hq.spike.measure.DataPurpose
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.function.BooleanSupplier
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import org.json.JSONObject

/**
 * A socket to the HQ on a server ([ServerHq]), so what starts waiting there reaches this phone in a second or two and not at
 * the next look. It asks for the waiting frames alone (`/ws?only=waiting`): no chat, no notes. On one, the phone reads that
 * HQ's pending list at once. With the socket up the timed look is only a backstop every five minutes ([Alerts]).
 */
object ServerLink {
    private const val PING_SECONDS = 240L
    private const val IDLE_MS = 15_000L
    private const val FIRST_WAIT_MS = 5_000L
    private const val MOST_WAIT_MS = 300_000L
    private const val STABLE_MS = 60_000L
    /** How long an older HQ, which sends every frame to whoever connects, is left alone. */
    private const val OLDER_PAUSE_MS = 3_600_000L
    private const val SHORT_FRAME = 600
    private val WAITING = listOf("inbox:change", "notification:badge_count", "notification:resolved", "stream_lag")

    @Volatile private var open = false
    @Volatile private var pausedUntil = 0L

    /** Whether the socket is open now. */
    @JvmStatic
    fun up(): Boolean = open

    /** Whether [frame] is one HQ sends to a socket that asked only for what waits. */
    fun isWaiting(frame: String): Boolean =
        frame.length < SHORT_FRAME && WAITING.any { frame.contains("\"type\":\"$it\"") }

    /** The socket's address on [address], which is always https ([ServerHq.normalize]). */
    fun socketUrl(address: String, ticket: String): String =
        "wss://${address.removePrefix("https://")}/ws?only=waiting&ticket=$ticket"

    /** Keeps the socket, on its own thread, for as long as [alive] answers true. */
    @JvmStatic
    fun start(c: Context, alive: BooleanSupplier) {
        Thread({ keep(c.applicationContext, alive) }, "server-link").start()
    }

    private fun keep(c: Context, alive: BooleanSupplier) {
        val http = OkHttpClient.Builder().pingInterval(PING_SECONDS, TimeUnit.SECONDS).build()
        val looks = Executors.newSingleThreadExecutor()
        val queued = AtomicBoolean()
        // Looks run off the socket's thread, and frames that arrive together ask for one look.
        val look = {
            if (queued.compareAndSet(false, true)) looks.execute {
                queued.set(false)
                Alerts.serverMoved(c)
            }
        }
        var wait = FIRST_WAIT_MS
        try {
            while (alive.asBoolean) {
                val server = ServerHq.current(c)
                if (server == null || SystemClock.elapsedRealtime() < pausedUntil) {
                    Thread.sleep(IDLE_MS)
                    continue
                }
                val began = SystemClock.elapsedRealtime()
                try {
                    hold(c, http, server, alive, look)
                } catch (e: Exception) {
                    Log.w(HubService.TAG, "server link failed: " + e.javaClass.simpleName)
                }
                if (SystemClock.elapsedRealtime() - began >= STABLE_MS) wait = FIRST_WAIT_MS
                Thread.sleep(wait)
                wait = minOf(wait * 2, MOST_WAIT_MS)
            }
        } catch (e: InterruptedException) {
            return
        } finally {
            open = false
            looks.shutdown()
        }
    }

    /** One connection, until it drops, the phone's sign-in changes or [alive] turns false. */
    private fun hold(c: Context, http: OkHttpClient, server: ServerHq.Server, alive: BooleanSupplier, look: () -> Unit) {
        // A refused sign-in is left to the timed look, which says so to the owner.
        val reply = ServerHq.call(server.address, "/api/ws-ticket", server.token, "{}", null)
        if (reply.status != 200) return
        val ticket = JSONObject(reply.body).getString("ticket")
        val ended = CountDownLatch(1)
        val request = Request.Builder().url(socketUrl(server.address, ticket)).header("X-HQ-Client", "android").build()
        val socket = http.newWebSocket(request, object : WebSocketListener() {
            override fun onOpen(webSocket: WebSocket, response: Response) {
                open = true
                // Whatever arrived while there was no socket.
                look()
            }

            override fun onMessage(webSocket: WebSocket, text: String) {
                Counters.get(c).addBytes(DataPurpose.ServerChecks, Counters.metered(c), text.length.toLong())
                if (isWaiting(text)) {
                    look()
                } else {
                    // This HQ does not know `only`: its chats would cost mobile data, so go back to looking by the clock.
                    pausedUntil = SystemClock.elapsedRealtime() + OLDER_PAUSE_MS
                    webSocket.cancel()
                }
            }

            override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                webSocket.close(1000, null)
            }

            override fun onClosed(webSocket: WebSocket, code: Int, reason: String) = ended.countDown()

            override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) = ended.countDown()
        })
        try {
            while (alive.asBoolean && !ended.await(IDLE_MS, TimeUnit.MILLISECONDS)) {
                if (ServerHq.current(c) != server) break
            }
        } finally {
            open = false
            socket.cancel()
        }
    }
}
