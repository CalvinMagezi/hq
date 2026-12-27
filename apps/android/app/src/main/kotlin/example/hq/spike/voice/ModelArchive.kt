package example.hq.spike.voice

import java.io.File
import java.io.IOException
import org.apache.commons.compress.archivers.tar.TarArchiveInputStream
import org.apache.commons.compress.compressors.bzip2.BZip2CompressorInputStream

/** Opens a checked .tar.bz2 of a speech model. */
object ModelArchive {
    /** Takes only the named entries, under the names this app chose, so an archive's own paths are never trusted. */
    fun unpack(archive: File, dir: File, wanted: Map<String, String>) {
        val found = mutableSetOf<String>()
        TarArchiveInputStream(BZip2CompressorInputStream(archive.inputStream().buffered())).use { tar ->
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
}
