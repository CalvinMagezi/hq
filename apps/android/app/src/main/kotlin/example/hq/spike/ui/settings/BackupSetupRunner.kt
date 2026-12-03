package example.hq.spike.ui.settings

import android.content.Context
import example.hq.spike.HubService
import example.hq.spike.R
import example.hq.spike.safe.BackupSetup
import example.hq.spike.ui.firstrun.RestoreLogic
import java.io.File
import java.io.IOException
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * The phone's side of "Turn on backups": asks `hq` for seven backup words (and the key file they make), and once the owner has shown they
 * wrote the words down, puts the key in place, writes the `backup:` block and restarts HQ so the daily backup starts. The words are read
 * from the child's output pipe, never from a file, and are not kept here.
 */
object BackupSetupRunner {
    private const val WAIT_SECONDS = 60L

    /** A catalogue sentence for what went wrong, or null when it worked. */
    sealed interface Outcome {
        data object Done : Outcome
        class Failed(@androidx.annotation.StringRes val sentence: Int) : Outcome
    }

    private fun home(app: Context) = File(app.filesDir, "hqhome")

    /** The seven words, or null when `hq` could not make them. Makes the new key file beside the real one; [turnOn] moves it into place. */
    suspend fun makeWords(context: Context): List<String>? = withContext(Dispatchers.IO) {
        val app = context.applicationContext
        val home = home(app)
        home.mkdirs()
        val pending = File(app.filesDir, BackupSetup.NEW_KEY_FILE)
        pending.delete()
        val lib = File(app.applicationInfo.nativeLibraryDir, "libhq.so")
        // The words are only ever on the output pipe. What the child logs goes to a file that is deleted at once.
        val log = File(app.cacheDir, "backup-phrase.log")
        val pb = ProcessBuilder(BackupSetup.command(lib.path, pending.path)).redirectError(log)
        pb.environment().apply {
            clear()
            putAll(RestoreLogic.env(home.path, app.cacheDir.path, File(home, "config.yaml").path, System.getenv("ANDROID_ROOT"), System.getenv("ANDROID_DATA")))
        }
        try {
            val child = pb.start()
            child.outputStream.close()
            val text = child.inputStream.bufferedReader().use { it.readText() }
            if (!child.waitFor(WAIT_SECONDS, TimeUnit.SECONDS)) {
                child.destroyForcibly()
                pending.delete()
                return@withContext null
            }
            val words = if (child.exitValue() == 0) BackupSetup.words(text) else null
            if (words == null) pending.delete()
            words
        } catch (_: IOException) {
            pending.delete()
            null
        } finally {
            log.delete()
        }
    }

    /** The owner left without confirming: the key made for words nobody wrote down is not kept. */
    fun discard(context: Context) {
        File(context.applicationContext.filesDir, BackupSetup.NEW_KEY_FILE).delete()
    }

    /** Puts the key in place and turns the daily backup on. Nothing is changed when the settings file cannot take the block. */
    suspend fun turnOn(context: Context): Outcome = withContext(Dispatchers.IO) {
        val app = context.applicationContext
        val files = app.filesDir
        val pending = File(files, BackupSetup.NEW_KEY_FILE)
        val key = File(files, BackupSetup.KEY_FILE)
        val backups = File(files, BackupSetup.DIR)
        val config = File(home(app), "config.yaml")
        if (!pending.isFile) return@withContext Outcome.Failed(R.string.bk_setup_failed)
        try {
            val existing = if (config.isFile) config.readText() else ""
            val text = when (val r = BackupSetup.withBackupBlock(existing, backups.path, key.path)) {
                BackupSetup.Result.HasOwnBackup -> return@withContext Outcome.Failed(R.string.bk_setup_own_block)
                is BackupSetup.Result.Written -> r.text
            }
            backups.mkdirs()
            // A key that is already there sealed backups this phone may still hold, so it is set aside, not replaced.
            if (key.exists()) Files.move(key.toPath(), File(key.path + ".old").toPath(), StandardCopyOption.REPLACE_EXISTING)
            Files.move(pending.toPath(), key.toPath(), StandardCopyOption.ATOMIC_MOVE)
            val tmp = File(config.path + ".tmp")
            tmp.writeText(text)
            if (!tmp.renameTo(config)) {
                tmp.delete()
                return@withContext Outcome.Failed(R.string.bk_setup_failed)
            }
            BackupMirror.markTurnedOn(files)
            HubService.restartHq()
            Outcome.Done
        } catch (_: IOException) {
            Outcome.Failed(R.string.bk_setup_failed)
        }
    }
}
