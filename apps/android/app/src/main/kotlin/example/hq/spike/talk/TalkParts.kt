package example.hq.spike.talk

import android.content.Context
import example.hq.spike.R
import example.hq.spike.download.DlState
import example.hq.spike.download.Downloads
import example.hq.spike.download.Item
import example.hq.spike.measure.DataPurpose
import example.hq.spike.voice.VoiceModels
import java.io.File
import java.io.IOException

/** Who HQ sounds like, by the number each had when the voices were compared. The first is the usual one. */
enum class TalkSpeaker(val id: Int, val label: Int, val file: String) {
    Nine(9, R.string.talk_phone_voice_nine, "voice-9.safetensors"),
    Seven(7, R.string.talk_phone_voice_seven, "voice-7.safetensors"),
}

/**
 * What a talk needs on the phone beside the speech model dictation already uses: HQ's voice, and the small model that tells speech
 * from noise. Each is one file, pinned by size and SHA-256, fetched once by the shared download engine and kept out of backups.
 */
class TalkParts(private val context: Context) {
    /** One file of a talk. It arrives as `talk-<id>` and is moved to [place]. */
    private class Part(val id: String, val name: Int, val url: String, val bytes: Long, val sha: String, val place: File)

    private val dir = File(File(context.noBackupFilesDir, "voice"), "talk")
    /** The voice's files, in a folder of their own for each version of the model. */
    val voice = File(dir, "phonon-" + MODEL_AT.take(8))
    val detector = File(dir, "silero_vad.onnx")
    private val speech = VoiceModels(context)

    private val parts = listOf(
        Part(VOICE_ID, R.string.talk_voice, "$MODEL/model.q8.gguf", VOICE_BYTES, "a7d9aad2cd6dc66473f24a08bc6d2939030ef4d751ef82349361fbef3272dbae", File(voice, "model.q8.gguf")),
        Part("talk-voice-settings", R.string.talk_phone_voice_part, "$MODEL/config.json", 4_634, "b5d0f88353638370d94035b7d73d7d6577c0554d78f8d7ecfd40490aae39ae85", File(voice, "config.json")),
        Part("talk-voice-words", R.string.talk_phone_voice_part, "$MODEL/tokenizer.json", 277_967, "691a00068fa7b989f2f3e5ae5daa2d1a5bb319f2d5360deafcfb19a8bb6e7936", File(voice, "tokenizer.json")),
        Part("talk-voice-9", R.string.talk_phone_voice_part, "$SPEAKERS/40QrMVgAxFiUnP9f.safetensors", 256_136, "0de1098d1051686a138d068e83ff09deb5053328bc74ec9541a1fdb90bfc24da", File(voice, TalkSpeaker.Nine.file)),
        Part("talk-voice-7", R.string.talk_phone_voice_part, "$SPEAKERS/4SZHfMpw-p46Ywgs.safetensors", 256_136, "6b3da6e2d796a20c51af892c482bd6509fb88267a221aff83c870843dee2a123", File(voice, TalkSpeaker.Seven.file)),
        Part(DETECTOR_ID, R.string.talk_phone_detector, DETECTOR, 643_854, "9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6", detector),
    )

    fun ready(): Boolean = speech.ready() && parts.all { it.place.isFile }

    /** What is still to fetch, in the order it is asked for. */
    fun missing(): List<Item> = buildList {
        if (!speech.ready()) add(speech.item())
        for (part in parts) if (!part.place.isFile) add(Item(part.id, context.getString(part.name), part.url, part.bytes, part.sha, DataPurpose.SpeechModel, part.bytes, part.id))
    }

    /** The speech model is here, checked, and still to be unpacked, which takes minutes on a budget phone. */
    fun packed(): Boolean = speech.arrived()

    /** Something has arrived that is not in its place yet. */
    fun arrived(): Boolean = packed() || parts.any { !it.place.isFile && came(it).isFile }

    private fun came(part: Part) = File(Downloads.dirOf(context), part.id)

    /**
     * Puts what has arrived in place. True when anything was. Holds a lock for as long as it unpacks, so never on the main thread;
     * the app calls it through [TalkPlacing]. [onShare] hears how far an archive is, from 0 to 1.
     */
    fun finish(onShare: (Float) -> Unit = {}): Boolean = synchronized(LOCK) {
        var placed = !speech.ready() && speech.finish(onShare)
        for (part in parts) {
            val came = came(part)
            if (part.place.isFile || !came.isFile) continue
            part.place.parentFile?.mkdirs()
            if (came.renameTo(part.place) || copied(came, part.place)) placed = true
        }
        placed
    }

    /** For a phone that keeps downloads on another volume than the app's own files. */
    private fun copied(from: File, to: File): Boolean {
        val half = File(to.path + ".part")
        return try {
            from.copyTo(half, overwrite = true)
            half.renameTo(to) && from.delete()
        } catch (_: IOException) {
            half.delete()
            false
        }
    }

    /** Removes HQ's voice from the phone; the speech model stays, since dictation uses it. */
    fun delete() = synchronized(LOCK) {
        dir.deleteRecursively()
        for (part in parts) {
            came(part).delete()
            Downloads.get(part.id)?.discard()
        }
    }

    /** What HQ's voice and the noise detector take on this phone. */
    fun onPhoneBytes(): Long = dir.walkTopDown().filter { it.isFile }.sumOf { it.length() }

    /** The voice before this one, on a phone that still has it. Nothing fetches it any more. */
    fun older(): File? = File(dir, "voice").takeIf { File(it, OLDER_MARK).isFile }

    companion object {
        private const val MODEL_AT = "a924866d9e6e2ad91fc3c797d3ef28587f021026"
        private const val MODEL = "https://huggingface.co/gradium/phonon-31m-en/resolve/$MODEL_AT"
        private const val SPEAKERS = "https://huggingface.co/gradium/phonon-voices/resolve/6eb682034a8b7ddf8b0cc14664975b93f1bcb403/voices"
        private const val DETECTOR = "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/silero_vad.onnx"
        const val VOICE_BYTES = 64_512_352L
        private const val OLDER_MARK = ".ok-82fa96f91c4e"
        private val LOCK = Any()

        const val VOICE_ID = "talk-voice-model"
        const val DETECTOR_ID = "talk-detector"
        val IDS = setOf(VoiceModels.ITEM_ID, VOICE_ID, "talk-voice-settings", "talk-voice-words", "talk-voice-9", "talk-voice-7", DETECTOR_ID)

        const val DURATION = "duration_predictor.int8.onnx"
        const val TEXT = "text_encoder.int8.onnx"
        const val VECTOR = "vector_estimator.int8.onnx"
        const val VOCODER = "vocoder.int8.onnx"
        const val SETTINGS = "tts.json"
        const val INDEXER = "unicode_indexer.bin"
        const val STYLE = "voice.bin"

        /**
         * Whether [states] shows one of these on its way, or asking the owner something. The next one is asked for by itself only
         * when the last has arrived.
         */
        fun busy(states: Map<String, DlState>): Boolean = states.any { (id, s) -> id in IDS && (s is DlState.Downloading || s is DlState.Checking) }
    }
}
