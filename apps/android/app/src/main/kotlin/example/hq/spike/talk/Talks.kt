package example.hq.spike.talk

import android.content.Context
import android.content.SharedPreferences
import android.media.AudioDeviceCallback
import android.media.AudioDeviceInfo
import android.media.AudioManager
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import example.hq.spike.data.HqServices
import example.hq.spike.engine.HqBinary
import example.hq.spike.voice.Ears
import example.hq.spike.voice.MediaPause
import example.hq.spike.voice.VoiceEngines
import java.io.File
import java.io.IOException

/** The app's one [TalkSession], and what the owner chose for it. */
object Talks {
    private const val PREFS = "talk"
    private const val KEY_VOICE = "voice"
    private const val KEY_ROUNDS = "rounds"
    private const val KEY_PACE = "pace"
    private const val KEY_WAITS = "waits"
    private const val KEY_WAIT_PARTS = "wait_parts"
    @Volatile private var session: TalkSession? = null

    fun session(context: Context): TalkSession = session ?: synchronized(this) {
        session ?: build(context.applicationContext).also { session = it }
    }

    fun voice(c: Context): TalkSpeaker = prefs(c).getInt(KEY_VOICE, 0).let { kept -> TalkSpeaker.entries.firstOrNull { it.id == kept } ?: TalkSpeaker.entries.first() }

    /** A phone that was too slow for these voices is measured again. */
    fun setVoice(c: Context, voice: TalkSpeaker) = prefs(c).edit().putInt(KEY_VOICE, voice.id).remove(KEY_PACE).apply()

    /** This phone was too slow for the voice, so HQ speaks with the one from before. */
    fun older(c: Context): Boolean = tooSlow(prefs(c).getFloat(KEY_PACE, 0f)) && TalkParts(c.applicationContext).older() != null

    private fun tooSlow(pace: Float) = pace > 0 && pace < TalkLead.ENOUGH

    fun usual(c: Context): TalkUsual.Usual? = prefs(c).let { kept ->
        TalkUsual.of(kept.getString(KEY_WAITS, "").orEmpty())?.copy(parts = TalkUsual.parts(kept.getString(KEY_WAIT_PARTS, "").orEmpty()))
    }

    private fun build(app: Context): TalkSession {
        val main = Handler(Looper.getMainLooper())
        return TalkSession(
            phone = Phone(app),
            dial = { callee -> TalkSocket(HqServices.get(app).client, callee) },
            answered = { waits ->
                val kept = prefs(app)
                kept.edit()
                    .putString(KEY_WAITS, TalkUsual.add(kept.getString(KEY_WAITS, "").orEmpty(), waits.total))
                    .putString(KEY_WAIT_PARTS, TalkUsual.addParts(kept.getString(KEY_WAIT_PARTS, "").orEmpty(), waits))
                    .apply()
            },
            later = { ms, work -> main.postDelayed(work, ms) },
        )
    }

    private fun prefs(c: Context) = c.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    /** The real microphone, speaker and models. */
    private class Phone(private val app: Context) : TalkPhone {
        private val audio = app.getSystemService(AudioManager::class.java)

        override fun run(on: () -> Boolean, begin: () -> Boolean, engine: (TalkEngine) -> Unit, tell: (TalkEvent) -> Unit) {
            val focus = MediaPause(audio)
            try {
                VoiceEngines.ears(app).lent { model -> talk(model, focus, on, begin, engine, tell) }
            } catch (e: Ears.Busy) {
                throw TalkFailed(TalkTrouble.NoMicrophone, e)
            } finally {
                focus.release()
            }
        }

        private fun talk(model: com.k2fsa.sherpa.onnx.OnlineRecognizer, focus: MediaPause, on: () -> Boolean, begin: () -> Boolean, engine: (TalkEngine) -> Unit, tell: (TalkEvent) -> Unit) {
            val parts = TalkParts(app)
            if (!parts.ready()) throw TalkFailed(TalkTrouble.Parts)
            val kept = prefs(app)
            val voice = speaking(parts, kept)
            val detector = SileroDetector(parts.detector)
            val ears = KrokoEars(model)
            val sound = TalkSound(app)
            val talk = TalkEngine(TalkTurns(ears, detector), voice, clock = SystemClock::elapsedRealtime, tell = tell)
            var earbuds = sound.earbuds()
            talk.earbuds(earbuds)
            val moved = object : AudioDeviceCallback() {
                override fun onAudioDevicesAdded(added: Array<out AudioDeviceInfo>?) = look()
                override fun onAudioDevicesRemoved(removed: Array<out AudioDeviceInfo>?) = look()
                private fun look() {
                    val now = sound.earbuds()
                    if (now == earbuds) return
                    earbuds = now
                    talk.earbuds(now)
                    tell(TalkEvent.Devices(now))
                }
            }
            var broke: TalkTrouble? = null
            val speaker = Thread({
                try {
                    sound.speak(voice.rate, { on() && broke == null }, talk::fill)
                } catch (e: IOException) {
                    broke = TalkTrouble.NoSpeaker
                }
            }, "talk-speaker")
            try {
                if (!begin()) return
                focus.hold()
                engine(talk)
                speaker.start()
                audio?.registerAudioDeviceCallback(moved, Handler(Looper.getMainLooper()))
                tell(TalkEvent.Ready(earbuds))
                if (!sound.hear({ on() && broke == null }, talk::sound)) broke = TalkTrouble.Silent
                broke?.let { throw TalkFailed(it) }
            } catch (e: IOException) {
                throw TalkFailed(TalkTrouble.NoMicrophone, e)
            } finally {
                audio?.unregisterAudioDeviceCallback(moved)
                val quiet = talk.close()
                if (broke == null) broke = TalkTrouble.Voice // Ends the speaker's loop when the talk failed.
                speaker.join(SPEAKER_WAIT_MS)
                ears.close()
                detector.close()
                if (voice is PhononVoice) kept.edit().putFloat(KEY_PACE, voice.pace.toFloat()).apply()
                // The older voice works inside the app, so it must not be taken from under a line.
                if (quiet || voice is PhononVoice) voice.close()
            }
        }

        /** HQ's voice, or the one from before where that is here and this phone cannot keep up with the new one. */
        private fun speaking(parts: TalkParts, kept: SharedPreferences): TalkVoice {
            val older = parts.older()
            val pace = kept.getFloat(KEY_PACE, 0f)
            if (older == null || !tooSlow(pace)) {
                try {
                    // The app's own copy of hq, and not a newer engine's: this code and that program speak the same frames.
                    val speaker = PhononVoice.start(HqBinary.bundled(app), parts.voice, File(parts.voice, voice(app).file))
                    val voice = PhononVoice(speaker, pace.toDouble(), SystemClock::elapsedRealtime)
                    kept.edit().putFloat(KEY_PACE, voice.pace.toFloat()).apply()
                    if (older == null || !tooSlow(voice.pace.toFloat())) return voice
                    voice.close()
                } catch (e: IOException) {
                    if (older == null) throw TalkFailed(TalkTrouble.Voice, e)
                } catch (e: PhononVoice.Broke) {
                    if (older == null) throw TalkFailed(TalkTrouble.Voice, e)
                }
            }
            val voice = SupertonicVoice(older, 0, kept.getInt(KEY_ROUNDS, 0), clock = SystemClock::elapsedRealtime)
            kept.edit().putInt(KEY_ROUNDS, voice.rounds).apply()
            return voice
        }
    }

    private const val SPEAKER_WAIT_MS = 1_000L
}
