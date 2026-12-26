package example.hq.spike.ui.firstrun

import android.content.Context
import android.net.Uri
import android.system.Os
import example.hq.spike.HubService
import example.hq.spike.ui.startup.StartupWords
import java.io.File
import java.io.IOException
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** What unlocks the backup. Held in memory only; the passphrase reaches `hq restore` through a private file, never its command line. */
sealed interface BackupSecret {
    class Passphrase(val text: String) : BackupSecret
    class KeyFile(val uri: Uri) : BackupSecret

    /** The seven backup words. Written only to the private secret file, never logged or passed as an argument. */
    class Words(val text: String) : BackupSecret
}

/** The three ways to open a backup, words first. */
enum class SecretKind { Words, Passphrase, KeyFile }

/** What is missing before a restore may start. */
enum class RestoreProblem { None, NeedsWords, PassphraseShort, NeedsKey }

/** Why a restore failed: a catalogue sentence, or the reason the child printed. */
sealed interface RestoreFailure {
    data class Sentence(@androidx.annotation.StringRes val id: Int) : RestoreFailure
    data class Reason(val text: String) : RestoreFailure
}

sealed interface RestoreOutcome {
    data object Done : RestoreOutcome
    class Failed(val reason: String) : RestoreOutcome
}

/** The pure parts of a restore: the command, its environment and the checks before it. */
object RestoreLogic {
    /** Room kept free on the phone after unpacking a copy (the "almost full" line is 200 MB, D-5). */
    const val SPACE_MARGIN_BYTES = 200L * 1024 * 1024
    private const val COPY_BUFFER_BYTES = 64 * 1024

    const val MIN_PASSPHRASE = 10
    const val FILE_MODE = 384 // 0600: hq refuses a key file anyone else can read

    fun passphraseProblem(text: String): String? = if (text.trim().length < MIN_PASSPHRASE) FirstRunWords.ERR_PASSPHRASE_SHORT else null

    /**
     * The whole command line. It names files only: the passphrase or key is in [secret], so it can never show in a
     * process list or a crash report.
     */
    fun args(lib: String, archive: String, into: String, secret: String, kind: SecretKind): List<String> =
        listOf(lib, "restore", archive, "--into", into, flagFor(kind), secret)

    private fun flagFor(kind: SecretKind) = when (kind) {
        SecretKind.Words -> "--phrase-file"
        SecretKind.KeyFile -> "--key-file"
        SecretKind.Passphrase -> "--passphrase-file"
    }

    /** Exit 3 means the secret did not open the backup (or its start is damaged); any other exit keeps the child's own reason. */
    fun failureFor(exit: Int, kind: SecretKind, reason: String): RestoreFailure = when {
        exit == EXIT_WRONG_SECRET && kind == SecretKind.Words -> RestoreFailure.Sentence(example.hq.spike.R.string.restore_wrong_words)
        exit == EXIT_WRONG_SECRET -> RestoreFailure.Sentence(example.hq.spike.R.string.restore_wrong_secret)
        else -> RestoreFailure.Reason(reason)
    }

    private const val EXIT_WRONG_SECRET = 3

    /** The checks before a restore. Words get no length check: `hq` names a bad word by its position. */
    fun problemFor(kind: SecretKind, text: String, keyChosen: Boolean): RestoreProblem = when (kind) {
        SecretKind.Words -> if (text.isBlank()) RestoreProblem.NeedsWords else RestoreProblem.None
        SecretKind.Passphrase -> if (passphraseProblem(text) != null) RestoreProblem.PassphraseShort else RestoreProblem.None
        SecretKind.KeyFile -> if (keyChosen) RestoreProblem.None else RestoreProblem.NeedsKey
    }

    /** The words as one line with single spaces, which is what `--phrase-file` reads. */
    fun wordsFileText(text: String): String = text.trim().split(Regex("\\s+")).joinToString(" ") + "\n"

    /** The child sees only what it needs: nothing from the app's environment, and no credential. */
    fun env(home: String, tmp: String, config: String, androidRoot: String?, androidData: String?): Map<String, String> = buildMap {
        put("HOME", home)
        put("TMPDIR", tmp)
        put("HQ_CONFIG_PATH", config)
        androidRoot?.let { put("ANDROID_ROOT", it) }
        androidData?.let { put("ANDROID_DATA", it) }
    }

    /** True when the file starts with a zip's `PK\u0003\u0004`: a copy saved by safe mode, which has no secret. */
    fun isZip(file: java.io.File): Boolean = try {
        file.inputStream().use(::startsLikeZip)
    } catch (_: IOException) {
        false
    }

    private fun startsLikeZip(input: java.io.InputStream): Boolean {
        val b = ByteArray(ZIP_MAGIC.size)
        return input.read(b) == b.size && b.contentEquals(ZIP_MAGIC)
    }

    private val ZIP_MAGIC = byteArrayOf('P'.code.toByte(), 'K'.code.toByte(), 3, 4)

    /** [isZip] for a file the owner picked, read through the content resolver. */
    fun isZipUri(context: android.content.Context, uri: android.net.Uri): Boolean = try {
        context.contentResolver.openInputStream(uri)?.use(::startsLikeZip) ?: false
    } catch (_: IOException) {
        false
    }

    /**
     * Unpacks a safe-mode copy into [into]. A name that would land outside it (`..`, an absolute path) is refused, and a name that is
     * a symlink target never matters because only plain files are written.
     */
    fun unzip(zip: java.io.File, into: java.io.File, spaceLeft: Long = into.absoluteFile.let { it.parentFile ?: it }.usableSpace) {
        val root = into.canonicalFile
        into.mkdirs()
        java.util.zip.ZipFile(zip).use { z ->
            // A copy that would not fit (or claims to be absurdly large) is refused before anything is written.
            val total = z.entries().asSequence().sumOf { maxOf(it.size, 0L) }
            if (total > spaceLeft - SPACE_MARGIN_BYTES) throw IOException("not enough space")
            var written = 0L
            for (entry in z.entries()) {
                val target = java.io.File(root, entry.name).canonicalFile
                if (target.path != root.path && !target.path.startsWith(root.path + java.io.File.separator)) throw IOException("unsafe name")
                if (entry.isDirectory) { target.mkdirs(); continue }
                target.parentFile?.mkdirs()
                // The sizes a zip claims can lie, so what is written is counted too.
                val budget = minOf(total, spaceLeft - SPACE_MARGIN_BYTES) - written
                written += z.getInputStream(entry).use { input -> target.outputStream().use { out -> copyCapped(input, out, budget) } }
            }
        }
    }

    /** Copies at most [budget] bytes; a stream with more is refused. Returns how many were copied. */
    private fun copyCapped(input: java.io.InputStream, out: java.io.OutputStream, budget: Long): Long {
        val buf = ByteArray(COPY_BUFFER_BYTES)
        var copied = 0L
        while (true) {
            val n = input.read(buf)
            if (n < 0) return copied
            copied += n
            if (copied > budget) throw IOException("the copy is larger than it says")
            out.write(buf, 0, n)
        }
    }

    private const val LEFTOVER_PREFIX = ".hq-restore-"
    private const val LEFTOVER_HEX = 12 // hq-backup: 6 random bytes, hex encoded

    /** True for exactly `.hq-restore-` plus 12 hex digits, the name `hq restore` gives its work folder. */
    fun isRestoreLeftover(name: String): Boolean = name.startsWith(LEFTOVER_PREFIX) &&
        name.length == LEFTOVER_PREFIX.length + LEFTOVER_HEX &&
        name.substring(LEFTOVER_PREFIX.length).all { it in '0'..'9' || it in 'a'..'f' }

    /**
     * Deletes the work folders an interrupted `hq restore` left directly inside [parent]. Only real folders with a
     * matching name are touched; a symbolic link is never followed (one inside a leftover is unlinked, not entered).
     * Returns how many were removed. A failure is swallowed: this must never fail a restore.
     */
    fun sweepLeftovers(parent: java.io.File): Int {
        val names = parent.list() ?: return 0
        var removed = 0
        for (name in names.filter(::isRestoreLeftover)) {
            val path = java.io.File(parent, name).toPath()
            val real = try {
                java.nio.file.Files.isDirectory(path, java.nio.file.LinkOption.NOFOLLOW_LINKS)
            } catch (_: Exception) {
                false
            }
            if (!real) continue
            try {
                deleteTree(path)
                removed++
            } catch (_: Exception) {
            }
        }
        return removed
    }

    private fun deleteTree(path: java.nio.file.Path) {
        if (java.nio.file.Files.isDirectory(path, java.nio.file.LinkOption.NOFOLLOW_LINKS)) {
            java.nio.file.Files.newDirectoryStream(path).use { children -> children.forEach(::deleteTree) }
        }
        java.nio.file.Files.delete(path)
    }

    /** Writes zeros over a file without truncating it first, which would only let the old blocks go. */
    fun zeroInPlace(file: java.io.File) {
        java.io.RandomAccessFile(file, "rw").use { f ->
            val zeros = ByteArray(f.length().toInt())
            f.write(zeros)
            f.fd.sync()
        }
    }

    /** The first line of a passphrase file is the passphrase. */
    fun passphraseFileText(text: String): String = text.trim() + "\n"

    /** The last line the child printed, shortened and with token-like runs blanked, as a reason a person can read. */
    fun reason(output: List<String>): String = StartupWords.cleanLog(output.filter { it.isNotBlank() }, keep = 1).firstOrNull().orEmpty()
}

/**
 * Restores a `.hqbak` into a fresh folder beside the live vault, then swaps it in. hq is held stopped for the swap,
 * so nothing has the old vault open. A failed restore leaves the live vault as it was.
 *
 * `beforeSwap` sees the restored folder while the live vault is still in place; a reason from it stops the restore.
 */
object Restore {
    private const val WAIT_MINUTES = 30L
    private const val KILL_WAIT_SECONDS = 10L
    private const val BUFFER_BYTES = 64 * 1024
    private const val OUTPUT_TAIL = 8
    private const val WORK = "restore"
    private const val ARCHIVE = "backup.hqbak"
    private const val SECRET = "secret"
    private const val OUTPUT = "output.txt"

    private val running = java.util.concurrent.atomic.AtomicInteger()

    /** Removes what a restore left behind when the app was killed partway, the secret file included. */
    fun clearStale(context: Context) {
        if (running.get() == 0) wipe(File(context.applicationContext.cacheDir, WORK))
    }

    suspend fun run(context: Context, archive: Uri, secret: BackupSecret, beforeSwap: (File) -> String? = { null }): RestoreOutcome = withContext(Dispatchers.IO) {
        val app = context.applicationContext
        val work = File(app.cacheDir, WORK)
        val home = File(app.filesDir, "hqhome")
        val into = File(home, ".vault-restoring")
        val held = HubService.holdHq()
        running.incrementAndGet()
        try {
            if (!held) return@withContext RestoreOutcome.Failed("HQ would not stop. Try again in a minute.")
            RestoreLogic.sweepLeftovers(home)
            wipe(work)
            work.mkdirs()
            copy(app, archive, File(work, ARCHIVE))
            if (RestoreLogic.isZip(File(work, ARCHIVE))) return@withContext restoreZip(app, File(work, ARCHIVE), home, into)
            val secretFile = File(work, SECRET)
            secretFile.createNewFile()
            Os.chmod(secretFile.path, RestoreLogic.FILE_MODE)
            when (secret) {
                is BackupSecret.Passphrase -> secretFile.writeText(RestoreLogic.passphraseFileText(secret.text))
                is BackupSecret.KeyFile -> copy(app, secret.uri, secretFile)
                is BackupSecret.Words -> secretFile.writeText(RestoreLogic.wordsFileText(secret.text))
            }
            wipe(into)
            val lib = example.hq.spike.engine.HqBinary.current(app)
            val args = RestoreLogic.args(lib.path, File(work, ARCHIVE).path, into.path, secretFile.path, kindOf(secret))
            val output = File(work, OUTPUT)
            val exit = runChild(app, home, args, output)
            if (exit == null) {
                wipe(into)
                return@withContext RestoreOutcome.Failed("It took too long.")
            }
            if (exit != 0) {
                val reason = RestoreLogic.reason(output.readLines().takeLast(OUTPUT_TAIL))
                wipe(into)
                return@withContext RestoreOutcome.Failed(when (val f = RestoreLogic.failureFor(exit, kindOf(secret), reason)) {
                    is RestoreFailure.Sentence -> app.getString(f.id)
                    is RestoreFailure.Reason -> f.text
                })
            }
            putInPlace(home, into, beforeSwap)
        } catch (e: IOException) {
            wipe(into)
            RestoreOutcome.Failed("A file could not be read or written.")
        } catch (e: android.system.ErrnoException) {
            wipe(into)
            RestoreOutcome.Failed("A private file could not be made.")
        } finally {
            wipe(work)
            if (held) RestoreLogic.sweepLeftovers(home)
            if (held) HubService.releaseHq()
            running.decrementAndGet()
        }
    }

    /**
     * Like [run], but the new vault is written out by [command] (given `hq` and the folder to make) from a copy this phone
     * keeps current, so there is nothing to open and no secret. A failure leaves the live vault as it was.
     */
    suspend fun fromLiveCopy(context: Context, command: (String, String) -> List<String>, beforeSwap: (File) -> String?): RestoreOutcome = withContext(Dispatchers.IO) {
        val app = context.applicationContext
        val work = File(app.cacheDir, WORK)
        val home = File(app.filesDir, "hqhome")
        val into = File(home, ".vault-restoring")
        val held = HubService.holdHq()
        running.incrementAndGet()
        try {
            if (!held) return@withContext RestoreOutcome.Failed("HQ would not stop. Try again in a minute.")
            wipe(work)
            work.mkdirs()
            wipe(into)
            val lib = example.hq.spike.engine.HqBinary.current(app)
            val output = File(work, OUTPUT)
            val exit = runChild(app, home, command(lib.path, into.path), output)
            if (exit != 0) {
                val reason = if (exit == null) "It took too long." else RestoreLogic.reason(output.readLines().takeLast(OUTPUT_TAIL))
                wipe(into)
                return@withContext RestoreOutcome.Failed(reason)
            }
            putInPlace(home, into, beforeSwap)
        } catch (e: IOException) {
            wipe(into)
            RestoreOutcome.Failed("A file could not be read or written.")
        } finally {
            wipe(work)
            if (held) HubService.releaseHq()
            running.decrementAndGet()
        }
    }

    /** Runs `hq` with [args], its words going to [output]. Its exit code, or null when it had to be stopped. */
    private fun runChild(app: Context, home: File, args: List<String>, output: File): Int? {
        val pb = ProcessBuilder(args).redirectErrorStream(true).redirectOutput(output)
        pb.environment().apply {
            clear()
            putAll(RestoreLogic.env(home.path, app.cacheDir.path, File(home, "config.yaml").path, System.getenv("ANDROID_ROOT"), System.getenv("ANDROID_DATA")))
        }
        val child = pb.start()
        child.outputStream.close()
        if (child.waitFor(WAIT_MINUTES, TimeUnit.MINUTES)) return child.exitValue()
        child.destroyForcibly()
        // Nothing may be swept while the dying child can still write.
        child.waitFor(KILL_WAIT_SECONDS, TimeUnit.SECONDS)
        return null
    }

    private fun putInPlace(home: File, into: File, beforeSwap: (File) -> String?): RestoreOutcome {
        beforeSwap(into)?.let { reason ->
            wipe(into)
            return RestoreOutcome.Failed(reason)
        }
        if (!swap(home, into)) {
            wipe(into)
            return RestoreOutcome.Failed("The restored files could not be put in place.")
        }
        return RestoreOutcome.Done
    }

    private fun kindOf(secret: BackupSecret) = when (secret) {
        is BackupSecret.Words -> SecretKind.Words
        is BackupSecret.KeyFile -> SecretKind.KeyFile
        is BackupSecret.Passphrase -> SecretKind.Passphrase
    }

    /** A copy saved by safe mode: plain files, no secret. The same swap, then the same steps as a move to a new phone. */
    private fun restoreZip(app: Context, zip: File, home: File, into: File): RestoreOutcome {
        wipe(into)
        RestoreLogic.unzip(zip, into)
        // The old phone is forgotten in the unpacked copy, before it replaces anything: a failure here
        // leaves this phone's vault as it was.
        if (!MovedPhone.databaseOk(File(into, MovedPhone.DB))) MovedPhone.dropDatabase(into)
        if (!MovedPhone.forget(app, into)) {
            wipe(into)
            return RestoreOutcome.Failed(app.getString(example.hq.spike.R.string.moved_forget_failed))
        }
        if (!swap(home, into)) {
            wipe(into)
            return RestoreOutcome.Failed("The restored files could not be put in place.")
        }
        return RestoreOutcome.Done
    }

    /** Puts the restored folder where the vault lives, keeping the old one until the new one is in place. */
    private fun swap(home: File, restored: File): Boolean {
        val vault = File(home, ".vault")
        val old = File(home, ".vault-before-restore")
        wipe(old)
        if (vault.exists() && !vault.renameTo(old)) return false
        if (!restored.renameTo(vault)) {
            if (old.exists()) old.renameTo(vault)
            return false
        }
        wipe(old)
        return true
    }

    private fun copy(context: Context, from: Uri, to: File) {
        val input = context.contentResolver.openInputStream(from) ?: throw IOException("cannot open")
        input.use { source ->
            to.outputStream().use { out ->
                val buffer = ByteArray(BUFFER_BYTES)
                while (true) {
                    val n = source.read(buffer)
                    if (n < 0) break
                    out.write(buffer, 0, n)
                }
            }
        }
    }

    /** Deletes a file or folder. A secret file is overwritten with zeros first (flash storage may still keep old blocks). */
    private fun wipe(file: File) {
        if (!file.exists()) return
        if (file.isDirectory) {
            file.listFiles()?.forEach(::wipe)
        } else if (file.name == SECRET) {
            runCatching { RestoreLogic.zeroInPlace(file) }
        }
        file.delete()
    }
}
