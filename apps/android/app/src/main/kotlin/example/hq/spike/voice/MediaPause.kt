package example.hq.spike.voice

import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager

/**
 * Asks Android to pause whatever is playing while the sheet listens, so the microphone hears the owner and not the video behind
 * the sheet. Players such as YouTube pause on a short focus loss and play again when it is given back; [release] gives it back.
 * HQ plays no sound of its own, so it never needs the focus for itself.
 */
class MediaPause(private val audio: AudioManager?) {
    private var request: AudioFocusRequest? = null

    /** True while this sheet holds the focus. */
    val holding: Boolean get() = request != null

    fun hold() {
        val am = audio ?: return
        if (request != null) return
        val attrs = AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_ASSISTANT).setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build()
        val asked = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT_EXCLUSIVE).setAudioAttributes(attrs).setOnAudioFocusChangeListener { }.build()
        if (am.requestAudioFocus(asked) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED) request = asked
    }

    fun release() {
        val asked = request ?: return
        request = null
        audio?.abandonAudioFocusRequest(asked)
    }
}
