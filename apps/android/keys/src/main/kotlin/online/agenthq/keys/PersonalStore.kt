package online.agenthq.keys

import android.content.Context
import android.os.Handler
import android.os.Looper
import android.util.AtomicFile
import java.io.File
import java.util.concurrent.Executors

/**
 * Where [Personal] is kept: the app's private storage, never backed up. Read and written on a thread of its own,
 * so it never holds up the keys, and written when the keyboard leaves a text box rather than on every word.
 */
internal class PersonalStore(context: Context) {
    private val file = file(context)
    private val main = Handler(Looper.getMainLooper())
    private val worker = Executors.newSingleThreadExecutor { Thread(it, "keys-learned").apply { isDaemon = true } }
    private var from = forgotten

    /** The person had it all forgotten since it was loaded, so what is in memory must go too. */
    val outdated get() = from != forgotten

    fun load(inDictionary: (String) -> Boolean, ready: (Personal) -> Unit) {
        val asked = forgotten
        from = asked
        worker.execute {
            val read = Personal(inDictionary)
            runCatching { if (file.exists()) read.load(AtomicFile(file).readFully().decodeToString()) }
            main.post { if (asked == from && !worker.isShutdown) ready(read) }
        }
    }

    fun save(personal: Personal) {
        if (outdated || !personal.changed) return
        val text = personal.save()
        val asked = from
        worker.execute { write(asked, text) }
    }

    private fun write(asked: Int, text: String) = synchronized(lock) {
        // Not after a "forget": this is from before it.
        if (asked == forgotten) runCatching { writeWhole(file, text) }
    }

    /** Lets a write that is on its way finish. */
    fun release() = worker.shutdown()

    companion object {
        private val lock = Any()

        /** Bumped when the person asks for it all to be forgotten, so a running keyboard drops its copy too. */
        @Volatile private var forgotten = 0

        private fun file(context: Context) = File(context.noBackupFilesDir, "learned")

        fun forget(context: Context) = synchronized(lock) {
            forgotten++
            AtomicFile(file(context)).delete()
        }
    }
}

/** Replaces [file] in one step, so a phone that dies half way keeps the old one. */
internal fun writeWhole(file: File, text: String) {
    val atomic = AtomicFile(file)
    val out = atomic.startWrite()
    try {
        out.write(text.toByteArray())
        atomic.finishWrite(out)
    } catch (e: java.io.IOException) {
        atomic.failWrite(out)
        throw e
    }
}
