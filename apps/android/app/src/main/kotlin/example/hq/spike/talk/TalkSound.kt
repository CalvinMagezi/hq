package example.hq.spike.talk

import android.annotation.SuppressLint
import android.content.Context
import android.media.AudioAttributes
import android.media.AudioDeviceInfo
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioRecord
import android.media.AudioTrack
import android.media.MediaRecorder
import android.os.Build
import java.io.IOException

/** The microphone and the speaker of one talk. Sound goes from the microphone into the engine and from the engine to the speaker, and is written nowhere. */
class TalkSound(private val context: Context) {
    class NoMicrophone : IOException("the microphone did not open")
    class NoSpeaker : IOException("the speaker did not open")

    /**
     * Reads the microphone into [take] until [on] turns false or [take] says no, on the calling thread. It reads the phone's own
     * microphone with nothing cleaned out of it: HQ does not listen while its voice is on an open speaker.
     */
    // The talk screen asks for the permission before a talk begins.
    @SuppressLint("MissingPermission")
    fun hear(on: () -> Boolean, take: (FloatArray) -> Boolean): Boolean {
        val smallest = AudioRecord.getMinBufferSize(TalkTiming.RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
        val mic = AudioRecord(MediaRecorder.AudioSource.VOICE_RECOGNITION, TalkTiming.RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT, maxOf(smallest, TalkTiming.RATE * 2 * KEPT_SECONDS))
        val chunk = ShortArray(TalkTiming.FRAME)
        try {
            if (mic.state != AudioRecord.STATE_INITIALIZED) throw NoMicrophone()
            mic.startRecording()
            // Another app (a call, a recorder) holds it.
            if (mic.recordingState != AudioRecord.RECORDSTATE_RECORDING) throw NoMicrophone()
            while (on()) {
                val n = mic.read(chunk, 0, chunk.size)
                if (n < 0) throw NoMicrophone()
                if (n > 0 && !take(FloatArray(n) { chunk[it] / PCM_SCALE })) return false
            }
            return true
        } finally {
            chunk.fill(0)
            runCatching { mic.stop() }
            mic.release()
        }
    }

    /** Takes sound from [give] until [on] turns false, on the calling thread. [give] fills a piece and is told how far ahead of the ear it is, in ms. */
    fun speak(rate: Int, on: () -> Boolean, give: (FloatArray, Long) -> Unit) {
        val smallest = AudioTrack.getMinBufferSize(rate, AudioFormat.CHANNEL_OUT_MONO, AudioFormat.ENCODING_PCM_FLOAT)
        if (smallest <= 0) throw NoSpeaker()
        val track = AudioTrack.Builder()
            .setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_ASSISTANT).setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build())
            .setAudioFormat(AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_FLOAT).setSampleRate(rate).setChannelMask(AudioFormat.CHANNEL_OUT_MONO).build())
            .setBufferSizeInBytes(smallest).setTransferMode(AudioTrack.MODE_STREAM).setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY).build()
        val piece = FloatArray(rate / PIECES_A_SECOND)
        try {
            if (track.state != AudioTrack.STATE_INITIALIZED) throw NoSpeaker()
            track.play()
            var written = 0L
            while (on()) {
                // The head counts frames in 32 bits that wrap; a talk is far shorter than that.
                val waiting = written - (track.playbackHeadPosition.toLong() and 0xffffffffL)
                give(piece, waiting.coerceAtLeast(0) * 1000 / rate)
                val n = track.write(piece, 0, piece.size, AudioTrack.WRITE_BLOCKING)
                if (n < 0) throw NoSpeaker()
                written += n
            }
        } finally {
            piece.fill(0f)
            runCatching { track.pause(); track.flush() }
            track.release()
        }
    }

    /** Whether HQ's voice goes into the person's ears and not out of a speaker the microphone would hear. */
    fun earbuds(): Boolean = context.getSystemService(AudioManager::class.java)?.getDevices(AudioManager.GET_DEVICES_OUTPUTS).orEmpty()
        .any { inEars(it.type, it.productName?.toString().orEmpty()) }

    companion object {
        private const val PCM_SCALE = 32_768f
        /** Decoding on a slow phone falls behind for a moment; Android keeps what is said meanwhile. */
        private const val KEPT_SECONDS = 4
        private const val PIECES_A_SECOND = 50

        /**
         * Android calls Bluetooth earbuds and a Bluetooth speaker the same, so only the name tells them apart. One it does not know
         * counts as a speaker: then HQ cannot be cut in on, which is better than HQ answering itself.
         */
        fun inEars(type: Int, name: String): Boolean = when (type) {
            AudioDeviceInfo.TYPE_WIRED_HEADSET, AudioDeviceInfo.TYPE_WIRED_HEADPHONES, AudioDeviceInfo.TYPE_USB_HEADSET -> true
            AudioDeviceInfo.TYPE_BLUETOOTH_A2DP, AudioDeviceInfo.TYPE_BLUETOOTH_SCO -> NAMES.any { it in name.lowercase() }
            else -> (Build.VERSION.SDK_INT >= 28 && type == AudioDeviceInfo.TYPE_HEARING_AID) || (Build.VERSION.SDK_INT >= 31 && type == AudioDeviceInfo.TYPE_BLE_HEADSET)
        }

        private val NAMES = listOf("airpods", "headphone", "headset", "earphone", "earbud", "buds", "beats", "freebuds")
    }
}
