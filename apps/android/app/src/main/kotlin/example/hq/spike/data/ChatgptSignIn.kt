package example.hq.spike.data

import android.content.Context
import android.content.Intent
import android.net.Uri
import example.hq.spike.R
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONObject
import java.io.IOException
import java.io.InputStream
import java.net.InetAddress
import java.net.ServerSocket
import java.net.SocketTimeoutException

/** Where HQ's ChatGPT connection stands, as the phone shows it. */
sealed interface ChatgptState {
    /** Not asked yet. */
    data object Unknown : ChatgptState

    data object Idle : ChatgptState

    data object Starting : ChatgptState

    data class Waiting(val url: String, val rejected: String? = null) : ChatgptState

    data object Checking : ChatgptState

    data class Connected(
        val email: String,
        val model: String,
        val answering: Boolean,
        val background: Boolean,
        val models: List<Pair<String, String>> = emptyList(),
    ) : ChatgptState

    data class Failed(val message: String, val next: String = "") : ChatgptState
}

/** The pure parts of the sign-in: what HQ's answers mean and which request from the browser counts. */
object ChatgptWire {
    const val CALLBACK_PATH = "/auth/callback"
    private const val MAX_REQUEST = 16 * 1024

    fun state(answer: JSONObject): ChatgptState = when (answer.optString("phase")) {
        "waiting" -> ChatgptState.Waiting(
            answer.optString("authorize_url"),
            answer.optJSONObject("rejected")?.let { "${it.optString("message")} ${it.optString("next")}".trim() },
        )
        "checking" -> ChatgptState.Checking
        "failed" -> ChatgptState.Failed(answer.optString("message"), answer.optString("next"))
        else -> if (answer.optBoolean("connected")) {
            ChatgptState.Connected(
                email = answer.text("email"),
                model = answer.text("model"),
                answering = answer.optBoolean("answering"),
                background = answer.optBoolean("background"),
            )
        } else {
            ChatgptState.Idle
        }
    }

    private fun JSONObject.text(key: String) = if (isNull(key)) "" else optString(key)

    fun models(answer: JSONObject): List<Pair<String, String>> {
        val list = answer.optJSONArray("models") ?: return emptyList()
        return (0 until list.length()).map { list.getJSONObject(it) }.map { it.optString("id") to it.optString("name") }
    }

    /** The head of one request, up to the empty line. Null when it is cut short or too long. */
    fun head(input: InputStream): String? {
        val bytes = StringBuilder()
        while (!bytes.endsWith("\r\n\r\n")) {
            val b = input.read()
            if (b < 0 || bytes.length >= MAX_REQUEST) return null
            bytes.append(b.toChar())
        }
        return bytes.toString()
    }

    /**
     * The address the browser asked for, when it is the sign-in coming back to this listener by number. A page on another
     * site that resolves its own name to this phone carries that name in `Host`.
     */
    fun callback(head: String, port: Int): String? {
        val lines = head.split("\r\n")
        val first = lines.first().split(' ')
        if (first.size < 2 || first[0] != "GET" || !first[1].startsWith("$CALLBACK_PATH?")) return null
        val host = lines.drop(1).firstOrNull { it.startsWith("host:", ignoreCase = true) }?.substringAfter(':')?.trim()
        if (host != "127.0.0.1:$port") return null
        return "http://127.0.0.1:$port${first[1]}"
    }
}

/**
 * Sign in with ChatGPT from the phone. The browser comes back to `127.0.0.1` on this phone, so the phone listens there and
 * hands the address to HQ, whether HQ runs on this phone or on another computer. It lives as long as the process, so a
 * rotation or the trip to the browser does not lose the attempt.
 */
object ChatgptSignIn {
    private const val HUB_WAIT_MS = 30_000L
    private const val WAIT_MS = 600_000
    private const val REQUEST_MS = 10_000

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val mutable = MutableStateFlow<ChatgptState>(ChatgptState.Unknown)
    val state: StateFlow<ChatgptState> = mutable

    private var attempt: Job? = null
    private var server: ServerSocket? = null

    private fun client(context: Context) = HqServices.get(context).client

    /** Reads where HQ stands. A sign-in still waiting for the browser is left alone. */
    fun refresh(context: Context) {
        val app = context.applicationContext
        if (attempt?.isActive == true) return
        scope.launch { guarded(app) { show(app, client(app).json("/api/chatgpt")) } }
    }

    fun start(context: Context, answer: Boolean, background: Boolean) {
        val app = context.applicationContext
        stopListening()
        mutable.value = ChatgptState.Starting
        HqServices.ensureHubRunning(app)
        attempt = scope.launch {
            guarded(app) {
                val up = withTimeoutOrNull(HUB_WAIT_MS) {
                    while (!client(app).healthy()) delay(500)
                    true
                }
                if (up != true) throw HqUnavailable("hq did not start in time")
                val socket = ServerSocket(0, 4, InetAddress.getByName("127.0.0.1")).apply { soTimeout = WAIT_MS }
                server = socket
                val body = JSONObject().put("answer", answer).put("background", background).put("port", socket.localPort)
                val next = ChatgptWire.state(client(app).postJson("/api/chatgpt/signin", body))
                mutable.value = next
                if (next is ChatgptState.Waiting) {
                    open(app, next.url)
                    listen(app, socket)
                }
            }
        }
    }

    /** Serves the browser until the sign-in comes back. Everything else that knocks is turned away. */
    private suspend fun listen(context: Context, socket: ServerSocket) {
        socket.use {
            while (mutable.value is ChatgptState.Waiting) {
                val url = socket.accept().use { peer ->
                    peer.soTimeout = REQUEST_MS
                    val found = runCatching { ChatgptWire.head(peer.getInputStream()) }.getOrNull()
                        ?.let { head -> ChatgptWire.callback(head, socket.localPort) }
                    runCatching { peer.getOutputStream().write(page(context, found != null)) }
                    found
                } ?: continue
                forward(context, url)
            }
        }
    }

    private fun page(context: Context, ours: Boolean): ByteArray {
        val body = if (ours) {
            "<!doctype html><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">" +
                "<title>${context.getString(R.string.chatgpt_back_title)}</title><body style=\"font:17px system-ui;padding:24px\">" +
                "<h1>${context.getString(R.string.chatgpt_back_title)}</h1><p>${context.getString(R.string.chatgpt_back_line)}</p>"
        } else {
            ""
        }
        val bytes = body.toByteArray()
        val status = if (ours) "200 OK" else "404 Not Found"
        val head = "HTTP/1.1 $status\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: ${bytes.size}\r\n" +
            "Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n"
        return head.toByteArray() + bytes
    }

    private suspend fun forward(context: Context, url: String) {
        show(context, client(context).postJson("/api/chatgpt/signin/callback", JSONObject().put("url", url)))
    }

    /** An address the person pasted, for when the browser did not reach this phone. */
    fun paste(context: Context, url: String) {
        val app = context.applicationContext
        if (url.isBlank()) return
        scope.launch {
            guarded(app) {
                forward(app, url.trim())
                if (mutable.value !is ChatgptState.Waiting) stopListening()
            }
        }
    }

    fun cancel(context: Context) {
        val app = context.applicationContext
        stopListening()
        mutable.value = ChatgptState.Idle
        scope.launch { guarded(app) { show(app, client(app).deleteJson("/api/chatgpt/signin")) } }
    }

    fun signOut(context: Context) {
        val app = context.applicationContext
        scope.launch { guarded(app) { show(app, client(app).postJson("/api/chatgpt/signout")) } }
    }

    fun change(context: Context, change: JSONObject) {
        val app = context.applicationContext
        scope.launch { guarded(app) { show(app, client(app).postJson("/api/chatgpt/settings", change)) } }
    }

    private suspend fun show(context: Context, answer: JSONObject) {
        var next = ChatgptWire.state(answer)
        if (next is ChatgptState.Connected) {
            val models = runCatching { ChatgptWire.models(client(context).json("/api/chatgpt/models")) }.getOrDefault(emptyList())
            next = next.copy(models = models)
        }
        mutable.value = next
    }

    private suspend fun guarded(context: Context, block: suspend () -> Unit) {
        try {
            block()
        } catch (e: HqUnavailable) {
            mutable.value = ChatgptState.Failed(e.serverMessage ?: context.getString(R.string.chatgpt_start_failed))
        } catch (e: SocketTimeoutException) {
            // Nobody came back from the browser in time.
            mutable.value = ChatgptState.Failed(context.getString(R.string.chatgpt_start_failed))
        } catch (e: IOException) {
            // A closed listener means the attempt was stopped on purpose.
            if (mutable.value is ChatgptState.Waiting && server?.isClosed == false) {
                mutable.value = ChatgptState.Failed(context.getString(R.string.chatgpt_start_failed))
            }
        }
    }

    private fun stopListening() {
        attempt?.cancel()
        attempt = null
        runCatching { server?.close() }
        server = null
    }

    fun open(context: Context, url: String) {
        if (!url.startsWith("https://")) return
        runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
    }
}
