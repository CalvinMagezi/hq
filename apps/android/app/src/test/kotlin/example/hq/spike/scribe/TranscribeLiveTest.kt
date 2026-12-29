package example.hq.spike.scribe

import com.k2fsa.sherpa.onnx.OnlineRecognizer
import example.hq.spike.voice.Ears
import java.io.File
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test

/**
 * The phone's real speech model writing out recordings, on a computer. A diagnostic, not a gate: it runs only when
 * HQ_TALK_MODELS names a folder with the unpacked Kroko folder as `stt`, HQ_NOTES a folder of recordings as raw 16 kHz mono
 * 32-bit float files (`.f32`), and HQ_TALK_LIB the folder of the same release's desktop libraries (as for TalkLiveTest).
 */
class TranscribeLiveTest {
    private val models = System.getenv("HQ_TALK_MODELS")?.let(::File)
    private val notes = System.getenv("HQ_NOTES")?.let(::File)

    @Test fun recordingsAreWrittenOut() {
        assumeTrue(models != null && notes != null)
        val recognizer = OnlineRecognizer(null, Ears.config(File(models!!, "stt")))
        for (note in notes!!.listFiles { f -> f.extension == "f32" }!!.sorted()) {
            val bytes = java.nio.ByteBuffer.wrap(note.readBytes()).order(java.nio.ByteOrder.LITTLE_ENDIAN).asFloatBuffer()
            val sound = FloatArray(bytes.remaining()).also { bytes.get(it) }
            val from = System.currentTimeMillis()
            val words = Transcribe.write(recognizer) { sink -> sound.toList().chunked(1_600).forEach { sink(it.toFloatArray()) } }
            println("${note.name}: ${sound.size / 16_000} s in ${System.currentTimeMillis() - from} ms: $words")
            assertTrue(note.name, words.isNotBlank())
        }
        recognizer.release()
    }
}
