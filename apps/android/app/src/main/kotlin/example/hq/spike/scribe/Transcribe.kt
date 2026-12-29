package example.hq.spike.scribe

import com.k2fsa.sherpa.onnx.OnlineRecognizer
import example.hq.spike.voice.Ears
import example.hq.spike.voice.LastWords

/**
 * Writes out a recording with the phone's speech model, the one dictation uses. The recording is one stream, decoded as it is
 * handed over, so a long one is never held in memory. Blocking; call it off the main thread.
 */
object Transcribe {
    private const val RATE = 16_000

    /**
     * Writes out what [feed] hands to its sink, as 16 kHz mono floats. What [feed] or the sink throws is thrown here, which is
     * how a caller stops it: the sink calls [stopped] before each piece. An empty answer means no words were heard.
     */
    fun write(recognizer: OnlineRecognizer, stopped: () -> Unit = {}, feed: (sink: (FloatArray) -> Unit) -> Unit): String {
        val stream = recognizer.createStream()
        fun read() {
            while (recognizer.isReady(stream)) recognizer.decode(stream)
        }
        try {
            feed { sound ->
                stopped()
                stream.acceptWaveform(sound, RATE)
                read()
            }
            LastWords.letOut(quiet = { stream.acceptWaveform(FloatArray(it), RATE) }, ready = { recognizer.isReady(stream) }, decode = { recognizer.decode(stream) })
            stream.inputFinished()
            read()
            return Ears.readable(recognizer.getResult(stream).text)
        } finally {
            stream.release()
        }
    }
}
