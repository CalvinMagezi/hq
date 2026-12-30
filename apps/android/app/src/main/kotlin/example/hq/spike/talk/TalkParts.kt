package example.hq.spike.talk

import android.content.Context
import example.hq.spike.R
import example.hq.spike.download.DlState
import example.hq.spike.download.Downloads
import example.hq.spike.download.Item
import example.hq.spike.measure.DataPurpose
import example.hq.spike.voice.ModelArchive
import example.hq.spike.voice.VoiceModels
import java.io.File
import java.io.IOException

/**
 * What a talk needs on the phone beside the speech model dictation already uses: HQ's voice, and the small model that tells speech
 * from noise. The same files as on the Mac (`crates/hq-desktop/src/talk/parts.rs`), pinned by size and SHA-256, fetched once by the
 * shared download engine and kept out of backups.
 */
class TalkParts(private val context: Context) {
    private val dir = File(File(context.noBackupFilesDir, "voice"), "talk")
    val voice = File(dir, "voice")
    val detector = File(dir, "silero_vad.onnx")
    private val speech = VoiceModels(context)

    fun ready(): Boolean = speech.ready() && voiceMark().isFile && detector.isFile

    /** What is still to fetch, in the order it is asked for. */
    fun missing(): List<Item> = buildList {
        if (!speech.ready()) add(speech.item())
        if (!voiceMark().isFile) add(voiceItem())
        if (!detector.isFile) add(detectorItem())
    }

    /** One of the two archives is here, checked, and still to be unpacked, which takes minutes on a budget phone. */
    fun packed(): Boolean = speech.arrived() || (!voiceMark().isFile && File(Downloads.dirOf(context), VOICE_ARCHIVE).isFile)

    /** Something has arrived that is not in its place yet. */
    fun arrived(): Boolean = packed() || (!detector.isFile && File(Downloads.dirOf(context), DETECTOR_FILE).isFile)

    /**
     * Puts what has arrived in place. True when anything was. Holds a lock for as long as it unpacks, so never on the main thread;
     * the app calls it through [TalkPlacing]. [onShare] hears how far an archive is, from 0 to 1.
     */
    fun finish(onShare: (Float) -> Unit = {}): Boolean = synchronized(LOCK) {
        var placed = false
        if (!speech.ready() && speech.finish(onShare)) placed = true
        val packed = File(Downloads.dirOf(context), VOICE_ARCHIVE)
        if (!voiceMark().isFile && packed.isFile) {
            voice.mkdirs()
            try {
                ModelArchive.unpack(packed, voice, VOICE_FILES.associateBy { "$VOICE_DIR/$it" }, onShare)
                voiceMark().writeText(VOICE_SHA)
                packed.delete()
                placed = true
            } catch (_: IOException) {
                voice.deleteRecursively()
            }
        }
        val small = File(Downloads.dirOf(context), DETECTOR_FILE)
        if (!detector.isFile && small.isFile) {
            dir.mkdirs()
            val tmp = File(dir, "detector.part")
            try {
                small.copyTo(tmp, overwrite = true)
                if (tmp.renameTo(detector)) {
                    small.delete()
                    placed = true
                }
            } catch (_: IOException) {
                tmp.delete()
            }
        }
        placed
    }

    /** Removes HQ's voice from the phone; the speech model stays, since dictation uses it. */
    fun delete() = synchronized(LOCK) {
        dir.deleteRecursively()
        for ((id, file) in listOf(VOICE_ID to VOICE_ARCHIVE, DETECTOR_ID to DETECTOR_FILE)) {
            File(Downloads.dirOf(context), file).delete()
            Downloads.get(id)?.discard()
        }
    }

    /** What HQ's voice and the noise detector take on this phone. */
    fun onPhoneBytes(): Long = dir.walkTopDown().filter { it.isFile }.sumOf { it.length() }

    private fun voiceMark() = File(voice, ".ok-" + VOICE_SHA.take(12))

    private fun voiceItem() = Item(VOICE_ID, context.getString(R.string.talk_voice), "$RELEASES/tts-models/$VOICE_DIR.tar.bz2", VOICE_BYTES, VOICE_SHA, DataPurpose.SpeechModel, VOICE_UNPACKED, VOICE_ARCHIVE)

    private fun detectorItem() = Item(DETECTOR_ID, context.getString(R.string.talk_phone_detector), "$RELEASES/asr-models/silero_vad.onnx", DETECTOR_BYTES, DETECTOR_SHA, DataPurpose.SpeechModel, DETECTOR_BYTES, DETECTOR_FILE)

    companion object {
        private const val RELEASES = "https://github.com/k2-fsa/sherpa-onnx/releases/download"
        private const val VOICE_DIR = "sherpa-onnx-supertonic-3-tts-int8-2026-05-11"
        private const val VOICE_SHA = "82fa96f91c4ef8abaae3a14a3f4153facf88bed821d1f7331cec2700f432c427"
        const val VOICE_BYTES = 128_774_318L
        /** The files' own sizes, rounded up. */
        private const val VOICE_UNPACKED = 146_000_000L
        private const val VOICE_ARCHIVE = "talk-voice.tar.bz2"
        private const val DETECTOR_SHA = "9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6"
        private const val DETECTOR_BYTES = 643_854L
        private const val DETECTOR_FILE = "silero_vad.onnx"
        private val LOCK = Any()

        const val VOICE_ID = "talk-voice"
        const val DETECTOR_ID = "talk-detector"
        val IDS = setOf(VoiceModels.ITEM_ID, VOICE_ID, DETECTOR_ID)

        const val DURATION = "duration_predictor.int8.onnx"
        const val TEXT = "text_encoder.int8.onnx"
        const val VECTOR = "vector_estimator.int8.onnx"
        const val VOCODER = "vocoder.int8.onnx"
        const val SETTINGS = "tts.json"
        const val INDEXER = "unicode_indexer.bin"
        const val STYLE = "voice.bin"
        const val LICENSE = "LICENSE"
        private val VOICE_FILES = listOf(DURATION, TEXT, VECTOR, VOCODER, SETTINGS, INDEXER, STYLE, LICENSE)

        /**
         * Whether [states] shows one of these on its way, or asking the owner something. The next one is asked for by itself only
         * when the last has arrived.
         */
        fun busy(states: Map<String, DlState>): Boolean = states.any { (id, s) -> id in IDS && (s is DlState.Downloading || s is DlState.Checking) }
    }
}
