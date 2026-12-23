package online.agenthq.keys

import android.content.Context
import java.io.File

/**
 * Where [Personal] is kept: the app's private storage, never backed up. Written when the keyboard leaves a
 * field rather than on every word.
 */
internal object PersonalStore {
    private fun file(context: Context) = File(context.noBackupFilesDir, "learned")

    fun load(context: Context, personal: Personal) {
        runCatching { if (file(context).exists()) personal.load(file(context).readText()) }
    }

    fun save(context: Context, personal: Personal) {
        runCatching { file(context).writeText(personal.save()) }
    }

    /** Bumped when the person asks for it all to be forgotten, so a running keyboard drops its copy too. */
    @Volatile var forgotten = 0
        private set

    fun forget(context: Context) {
        file(context).delete()
        forgotten++
    }
}
