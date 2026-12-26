package example.hq.spike.screen

import android.net.LocalSocket
import android.net.LocalSocketAddress
import java.io.File
import java.io.IOException
import java.io.InputStream
import org.json.JSONException
import org.json.JSONObject

/**
 * The service's end of the line to hq (hq-tools `phone_app`): hq listens on a socket in this app's private folder, the service
 * connects, and hq asks one thing at a time, a JSON line each way. It is connected only while [wanted] says so, so with Screen
 * control off hq has nothing to ask.
 */
class ScreenLink(private val socket: File, private val wanted: () -> Boolean, private val handle: (JSONObject) -> JSONObject) {
    @Volatile private var open: LocalSocket? = null
    @Volatile private var running = true
    private val thread = Thread(::run, "hq-screen-link").apply { isDaemon = true }

    fun start() = thread.start()

    /** Ends the connection now: Stop, or the switch turned off. */
    fun drop() {
        val s = open ?: return
        runCatching { s.shutdownInput() }
        runCatching { s.shutdownOutput() }
        runCatching { s.close() }
    }

    fun close() {
        running = false
        drop()
        thread.interrupt()
    }

    private fun run() {
        while (running) {
            if (wanted()) {
                try {
                    serve()
                } catch (_: IOException) {
                    // hq is not up yet, or it restarted. Try again.
                } finally {
                    open = null
                }
            }
            try {
                Thread.sleep(RETRY_MS)
            } catch (_: InterruptedException) {
                return
            }
        }
    }

    private fun serve() {
        LocalSocket().use { s ->
            s.connect(LocalSocketAddress(socket.path, LocalSocketAddress.Namespace.FILESYSTEM))
            open = s
            val input = s.inputStream.buffered()
            val out = s.outputStream
            while (running) {
                val line = line(input) ?: return
                if (!wanted()) return
                out.write((answer(line) + "\n").toByteArray())
                out.flush()
            }
        }
    }

    private fun answer(line: String): String {
        val request = try {
            JSONObject(line)
        } catch (_: JSONException) {
            throw IOException("not a request")
        }
        val reply = JSONObject().put("id", request.opt("id"))
        try {
            reply.put("ok", handle(request))
        } catch (e: ScreenRefusal) {
            reply.put("code", e.code).put("message", e.message)
        } catch (e: Exception) {
            // Nothing from the screen goes into the message: only that it failed.
            reply.put("code", "screen_failed").put("message", "The phone could not do that.")
        }
        return reply.toString()
    }

    private fun line(input: InputStream): String? {
        val out = java.io.ByteArrayOutputStream()
        while (true) {
            val b = input.read()
            if (b < 0) return null
            if (b == '\n'.code) return out.toString(Charsets.UTF_8.name())
            out.write(b)
            if (out.size() > MAX_REQUEST) throw IOException("request too long")
        }
    }

    companion object {
        /** The socket's name inside hq's home folder (HubService sets the same path for hq). */
        const val SOCKET = "screen.sock"
        private const val RETRY_MS = 2_000L
        private const val MAX_REQUEST = 64 * 1024
    }
}
