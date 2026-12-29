package example.hq.spike.scribe

import android.content.Context
import example.hq.spike.R
import example.hq.spike.download.Downloads
import example.hq.spike.download.Item
import example.hq.spike.measure.DataPurpose
import java.io.File
import java.io.IOException
import java.util.zip.GZIPInputStream

/**
 * What writing out a recording needs on the phone: the program inside the app (`apps/scribe`, built on tinyasr) and two model files
 * it reads. The models come from the tinyasr repository at the same pinned commit as the program's source, are checked by size and
 * SHA-256, fetched once by the shared download engine and kept out of backups. Only the model files travel: no sound and no words.
 */
class ScribeParts(private val context: Context) {
    private val dir = File(context.noBackupFilesDir, "scribe")

    /** The names carry the start of the archive's SHA-256, so a new pin is fetched instead of the old file being read. */
    val model = File(dir, "model-${MODEL.sha256.take(MARK)}.tzf")
    val detector = File(dir, "detector-${DETECTOR.sha256.take(MARK)}.onnx")
    val program = File(context.applicationInfo.nativeLibraryDir, PROGRAM)

    /** A build made without the program offers no writing out; a shared recording is then handed to HQ as a file. */
    fun built(): Boolean = program.isFile

    fun ready(): Boolean = model.isFile && detector.isFile

    /** What is still to fetch, the large one first. */
    fun missing(): List<Item> = buildList {
        if (!model.isFile) add(item(MODEL, context.getString(R.string.share_voice_model)))
        if (!detector.isFile) add(item(DETECTOR, context.getString(R.string.share_voice_detector)))
    }

    /** Puts what has arrived in place. True when anything was. Safe to call at any time, off the main thread. */
    fun finish(): Boolean = synchronized(LOCK) {
        var placed = false
        for ((part, target) in listOf(MODEL to model, DETECTOR to detector)) {
            val packed = File(Downloads.dirOf(context), part.archive)
            if (target.isFile || !packed.isFile) continue
            if (unpack(packed, target)) placed = true
        }
        placed
    }

    private fun item(part: Part, name: String) =
        Item(part.id, name, "$MODELS/${part.file}", part.bytes, part.sha256, DataPurpose.SpeechModel, part.unpacked, part.archive)

    internal class Part(val id: String, val file: String, val bytes: Long, val sha256: String, val unpacked: Long) {
        val archive get() = "scribe-$file"
    }

    companion object {
        const val PROGRAM = "libhqscribe.so"
        private const val MARK = 12
        private val LOCK = Any()

        /** The commit `apps/scribe/fetch-tinyasr.sh` pins. */
        private const val MODELS = "https://raw.githubusercontent.com/dkaraush/tinyasr/8bdecc4d2bdd3eb53f3c7961372f8b102ea86dd0/models"

        internal val MODEL = Part("scribe-model", "en-es-it-pt.tzf.gz", 32_201_841, "7f2dcfcf16abd076769291aff538afa48ae08697c1ec69b90c7b9896f28b2e20", 36_923_569)
        internal val DETECTOR = Part("scribe-detector", "silero_vad.onnx.gz", 1_936_861, "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13", 2_204_103)

        val IDS = setOf(MODEL.id, DETECTOR.id)

        /** Unpacks a checked archive beside [target] first, so a half written file is never taken for the whole one. */
        internal fun unpack(packed: File, target: File): Boolean {
            target.parentFile?.mkdirs()
            val tmp = File(target.path + ".part")
            return try {
                GZIPInputStream(packed.inputStream().buffered()).use { input -> tmp.outputStream().use { input.copyTo(it) } }
                tmp.renameTo(target).also { if (it) packed.delete() }
            } catch (_: IOException) {
                tmp.delete()
                false
            }
        }
    }
}
