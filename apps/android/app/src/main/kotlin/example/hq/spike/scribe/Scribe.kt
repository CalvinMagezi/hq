package example.hq.spike.scribe

import java.io.IOException
import java.io.OutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.atomic.AtomicReference
import kotlin.concurrent.thread
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONException
import org.json.JSONObject

/** The program gave up, or stopped without finishing. */
class ScribeFailed(message: String) : Exception(message)

/**
 * Runs `hq-scribe` (`apps/scribe`): sound goes to its standard input as 16 kHz mono floats, and it answers one JSON line per piece
 * of text. It runs as its own process, opens no network connection and writes no file. Cancelling the coroutine stops it.
 */
class Scribe(private val command: List<String>) {
    /**
     * Writes out what [feed] hands to its sink. [feed] runs on its own thread; what it throws is thrown here. An empty answer
     * means no words were heard.
     */
    suspend fun write(feed: (sink: (FloatArray) -> Unit) -> Unit): String = coroutineScope {
        val process = ProcessBuilder(command).redirectErrorStream(true).start()
        // Ends the program as soon as the caller stops waiting, which also ends the blocking read below.
        val stop = launch(Dispatchers.Unconfined) {
            try {
                awaitCancellation()
            } finally {
                process.destroy()
            }
        }
        try {
            withContext(Dispatchers.IO) {
                val broke = AtomicReference<Throwable?>(null)
                val feeder = thread(name = "scribe-feed") {
                    try {
                        process.outputStream.buffered().use { out -> feed { send(out, it) } }
                    } catch (_: ProgramGone) {
                        // The program ended first; its answer says why.
                    } catch (e: Throwable) {
                        broke.set(e)
                        process.destroy()
                    }
                }
                val text = StringBuilder()
                var done = false
                var error: String? = null
                try {
                    process.inputStream.bufferedReader().forEachLine { line ->
                        val said = try { JSONObject(line) } catch (_: JSONException) { return@forEachLine }
                        when (said.optString("type")) {
                            "text" -> add(text, said.optString("text"))
                            "done" -> done = true
                            "error" -> error = said.optString("message")
                        }
                    }
                } catch (_: IOException) {
                    // The stream closes under the read when the program is stopped.
                }
                feeder.join()
                ensureActive()
                broke.get()?.let { throw it }
                error?.let { throw ScribeFailed(it) }
                if (!done) throw ScribeFailed("stopped early (${process.waitFor()})")
                text.toString().trim()
            }
        } finally {
            stop.cancel()
        }
    }

    private class ProgramGone : RuntimeException()

    private fun send(out: OutputStream, sound: FloatArray) {
        val bytes = ByteBuffer.allocate(sound.size * 4).order(ByteOrder.LITTLE_ENDIAN)
        bytes.asFloatBuffer().put(sound)
        try {
            out.write(bytes.array())
        } catch (_: IOException) {
            throw ProgramGone()
        }
    }

    companion object {
        fun of(parts: ScribeParts) = Scribe(listOf(parts.program.path, "--model", parts.model.path, "--vad", parts.detector.path))

        /** Pieces are sentences; one that starts a paragraph brings its own line break. */
        internal fun add(text: StringBuilder, piece: String) {
            if (piece.isEmpty()) return
            if (text.isNotEmpty() && !text.endsWith('\n') && !piece.startsWith('\n')) text.append(' ')
            text.append(piece)
        }
    }
}
