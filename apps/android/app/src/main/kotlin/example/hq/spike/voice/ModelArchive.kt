package example.hq.spike.voice

import java.io.File
import java.io.FilterInputStream
import java.io.IOException
import java.io.InputStream
import org.apache.commons.compress.archivers.tar.TarArchiveInputStream
import org.apache.commons.compress.compressors.bzip2.BZip2CompressorInputStream

/** Opens a checked .tar.bz2 of a speech model. */
object ModelArchive {
    /**
     * Takes only the named entries, under the names this app chose, so an archive's own paths are never trusted. Slow on a budget
     * phone (minutes for a hundred megabytes), so [onShare] hears how much of the archive has been read, from 0 to 1.
     */
    fun unpack(archive: File, dir: File, wanted: Map<String, String>, onShare: (Float) -> Unit = {}) {
        try {
            open(archive, dir, wanted, onShare)
        } catch (e: RuntimeException) {
            // The reader answers some broken archives this way; to the caller it is one that could not be read.
            throw IOException("could not read the model archive", e)
        }
    }

    private fun open(archive: File, dir: File, wanted: Map<String, String>, onShare: (Float) -> Unit) {
        val found = mutableSetOf<String>()
        val size = archive.length().coerceAtLeast(1)
        TarArchiveInputStream(BZip2CompressorInputStream(Counted(archive.inputStream()) { onShare((it.toFloat() / size).coerceAtMost(1f)) }.buffered(READ_BYTES))).use { tar ->
            while (true) {
                val entry = tar.nextEntry ?: break
                val name = wanted[entry.name] ?: continue
                val tmp = File(dir, "$name.part")
                tmp.outputStream().use { tar.copyTo(it) }
                if (!tmp.renameTo(File(dir, name))) throw IOException("could not place $name")
                found += entry.name
            }
        }
        val missing = wanted.keys - found
        if (missing.isNotEmpty()) throw IOException("model archive is missing ${missing.joinToString()}")
    }

    /** Tells how many bytes have been read so far, once per filled buffer. */
    private class Counted(from: InputStream, private val onRead: (Long) -> Unit) : FilterInputStream(from) {
        private var sofar = 0L

        override fun read(b: ByteArray, off: Int, len: Int): Int = super.read(b, off, len).also { n ->
            if (n > 0) {
                sofar += n
                onRead(sofar)
            }
        }
    }

    private const val READ_BYTES = 64 * 1024
}
