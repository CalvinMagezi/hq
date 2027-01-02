package example.hq.spike.bridge

import android.content.Context
import android.net.Uri
import example.hq.spike.HubService
import example.hq.spike.ui.firstrun.BackupSecret
import example.hq.spike.ui.firstrun.Restore
import example.hq.spike.ui.firstrun.RestoreLogic
import example.hq.spike.ui.firstrun.RestoreOutcome
import java.io.File
import java.io.IOException

/** What a take-over came to. */
sealed interface TakeoverOutcome {
    data object Done : TakeoverOutcome
    /** [unchanged]: nothing was put in place, so the same words can be put right and tried again. */
    class Failed(val reason: String, val unchanged: Boolean = false) : TakeoverOutcome
}

/**
 * Makes this phone the one that runs HQ, from a copy it holds of the HQ it was showing. There are two: the live copy, kept
 * about a minute behind on a phone that HQ lists in `bridge.standbys`, which needs nothing typed ([runLive]); and the newest
 * encrypted backup, which is opened with the backup words the owner just typed ([run]). Either way it puts the copy in place of this phone's own vault, stops showing the other phone and starts HQ in full.
 * The words are used once and not kept (`docs/plans/hub-follow-and-failover.md`: keeping them in the Keystore needs a way to read a sealed
 * value back, which the key vault deliberately has not got). A failed restore leaves this phone's vault and the follow as they were.
 *
 * The restored copy is the other phone's, so `hq bridge take-over` first puts this phone's own pairings back into it, claims the next
 * term, and lets that phone show this HQ. When that phone is heard from again it sees the newer term and turns its own HQ down
 * ([Handover.stepAside]). Until then it may still be running, so the screen says to use this only when it is off.
 *
 * A copy cannot know what the owner disconnected after it was made, so restoring one puts every connected app and agent key on
 * hold until they are turned back on. A planned move is the exception ([run] with `planned`): the other phone let go before the
 * copy was taken, so `--planned` lifts those holds.
 */
object Takeover {
    private const val WARM = "warm"
    private const val LIVE = "standby-copy"
    private const val BACKUP_SUFFIX = ".hqbak"
    private const val VERIFY_WAIT_MINUTES = 10L
    private const val CLAIM_WAIT_MINUTES = 2L
    private const val WRONG_SECRET_EXIT = 3

    /** The newest held copy, or null when none has arrived. */
    fun newestCopy(context: Context): File? = newestIn(File(context.filesDir, "hqhome"))

    private fun newestIn(home: File): File? =
        File(home, WARM).listFiles { f -> f.isFile && f.name.endsWith(BACKUP_SUFFIX) }?.maxByOrNull { it.lastModified() }

    /** When the live copy to take over from was last current, in milliseconds, or null to take over from a backup. */
    fun liveCopyAt(context: Context): Long? =
        liveAt(File(context.filesDir, "hqhome"), BridgeSupervisor.followTarget(context.applicationContext))

    /**
     * The live copy under [home] counts when it is a whole copy of [hub], the phone being shown, and no older than the newest
     * backup held. The engine writes `hub` and `as-of` beside it and takes `as-of` away while the copy is another phone's.
     */
    internal fun liveAt(home: File, hub: String?): Long? {
        if (hub == null) return null
        val dir = File(home, LIVE)
        fun line(name: String) = runCatching { File(dir, name).readText().trim() }.getOrNull()
        if (line("hub")?.equals(hub, ignoreCase = true) != true) return null
        val at = line("as-of")?.toLongOrNull() ?: return null
        return at.takeIf { it >= (newestIn(home)?.lastModified() ?: 0L) }
    }

    /** The command that writes the live copy out as a new vault at [into]. It checks every part of it first. */
    internal fun exportArgs(lib: String, into: String): List<String> = listOf(lib, "bridge", "standby", "--export", into)

    /** Plain words for how old a copy is, from the time the hub wrote it. */
    fun ageWordsFor(modifiedSec: Long, nowMs: Long): String = ageWords(modifiedSec, nowMs)

    internal fun ageWords(modifiedSec: Long, nowMs: Long): String {
        val minutes = ((nowMs / 1000 - modifiedSec).coerceAtLeast(0) / 60)
        return when {
            minutes < 1 -> "less than a minute old"
            minutes == 1L -> "1 minute old"
            minutes < 120 -> "$minutes minutes old"
            minutes < 48 * 60 -> "${minutes / 60} hours old"
            else -> "${minutes / (24 * 60)} days old"
        }
    }

    /** Opens the newest held copy with [words] and checks it, without changing anything. Null when it opens, otherwise why not. */
    fun checkWords(context: Context, words: String): String? {
        val copy = newestCopy(context) ?: return "No copy of that HQ has arrived on this phone yet, so the words cannot be checked. Wait for one, or check that this phone is on Wi-Fi or a charger."
        val app = context.applicationContext
        val secret = File(app.cacheDir, "words-check")
        return try {
            secret.createNewFile()
            android.system.Os.chmod(secret.path, RestoreLogic.FILE_MODE)
            secret.writeText(RestoreLogic.wordsFileText(words))
            val lib = example.hq.spike.engine.HqBinary.current(app)
            val home = File(app.filesDir, "hqhome")
            val output = File(app.cacheDir, "words-check-output.txt")
            val pb = ProcessBuilder(listOf(lib.path, "backup", "verify", copy.path, "--phrase-file", secret.path)).redirectErrorStream(true).redirectOutput(output)
            pb.environment().apply {
                clear()
                putAll(RestoreLogic.env(home.path, app.cacheDir.path, File(home, "config.yaml").path, System.getenv("ANDROID_ROOT"), System.getenv("ANDROID_DATA")))
            }
            val child = pb.start()
            child.outputStream.close()
            if (!child.waitFor(VERIFY_WAIT_MINUTES, java.util.concurrent.TimeUnit.MINUTES)) {
                child.destroyForcibly()
                "Checking the words took too long."
            } else if (child.exitValue() == 0) {
                null
            } else if (child.exitValue() == WRONG_SECRET_EXIT) {
                app.getString(example.hq.spike.R.string.restore_wrong_words)
            } else {
                RestoreLogic.reason(output.readLines().takeLast(8)).ifBlank { "The words could not be checked." }
            }
        } catch (e: IOException) {
            "The words could not be checked."
        } finally {
            runCatching { RestoreLogic.zeroInPlace(secret) }
            secret.delete()
            File(app.cacheDir, "words-check-output.txt").delete()
        }
    }

    /** The command that makes the restored folder this phone's own, run before it replaces the vault. It names folders and ids only. */
    internal fun claimArgs(lib: String, vault: String, hub: String?, keepCopy: Boolean = false, planned: Boolean = false): List<String> =
        listOf(lib, "bridge", "take-over", "--from", vault) +
            (if (hub != null) listOf("--hub", hub) else emptyList()) +
            (if (hub != null && keepCopy) listOf("--keep-copy") else emptyList()) +
            (if (planned) listOf("--planned") else emptyList())

    /** Keeps this phone's pairings in [restored] and claims the next term. Null when it worked, otherwise why not. */
    private fun claim(app: Context, restored: File, hub: String?, keepCopy: Boolean = false, planned: Boolean = false): String? {
        val home = File(app.filesDir, "hqhome")
        val lib = example.hq.spike.engine.HqBinary.current(app)
        val output = File(app.cacheDir, "takeover-output.txt")
        val pb = ProcessBuilder(claimArgs(lib.path, File(home, ".vault").path, hub, keepCopy, planned)).redirectErrorStream(true).redirectOutput(output)
        pb.environment().apply {
            clear()
            putAll(RestoreLogic.env(home.path, app.cacheDir.path, File(home, "config.yaml").path, System.getenv("ANDROID_ROOT"), System.getenv("ANDROID_DATA")))
            put("HQ_PROFILE", "mobile")
            put("HQ_VAULT_PATH", restored.path)
        }
        return try {
            val child = pb.start()
            child.outputStream.close()
            if (!child.waitFor(CLAIM_WAIT_MINUTES, java.util.concurrent.TimeUnit.MINUTES)) {
                child.destroyForcibly()
                "Keeping this phone's pairings took too long."
            } else if (child.exitValue() != 0) {
                RestoreLogic.reason(output.readLines().takeLast(8)).ifBlank { "This phone's pairings could not be kept." }
            } else {
                null
            }
        } catch (e: IOException) {
            "This phone's pairings could not be kept."
        } finally {
            output.delete()
        }
    }

    /** [planned] only when the other phone let go and the copy just fetched from it is the one taken over from. */
    suspend fun run(context: Context, words: String, planned: Boolean = false): TakeoverOutcome {
        val copy = newestCopy(context) ?: return TakeoverOutcome.Failed("No copy of that HQ has arrived on this phone yet.")
        val app = context.applicationContext
        val hub = BridgeSupervisor.followTarget(app)
        return finish(context, Restore.run(context, Uri.fromFile(copy), BackupSecret.Words(words)) { restored -> claim(app, restored, hub, planned = planned) })
    }

    /** Takes over from the live copy, with nothing to type. */
    suspend fun runLive(context: Context): TakeoverOutcome {
        val app = context.applicationContext
        val hub = BridgeSupervisor.followTarget(app)
        if (liveCopyAt(app) == null) return TakeoverOutcome.Failed("There is no live copy to take over from any more.", unchanged = true)
        // The owner had this phone keep a copy of that one; once it is back it keeps one of this.
        return finish(context, Restore.fromLiveCopy(context, ::exportArgs) { restored -> claim(app, restored, hub, keepCopy = true) })
    }

    private fun finish(context: Context, restore: RestoreOutcome): TakeoverOutcome = when (restore) {
        is RestoreOutcome.Failed -> TakeoverOutcome.Failed(restore.reason, unchanged = true)
        RestoreOutcome.Done -> {
            BridgeSupervisor.stopFollowing(context)
            // The bridge still has the replaced database open.
            BridgeSupervisor.restartBridge()
            try {
                HubService.switchMode(context, true)
                TakeoverOutcome.Done
            } catch (e: IOException) {
                TakeoverOutcome.Failed("The copy is in place, but HQ could not be started in full. Turn HQ on from Settings.")
            }
        }
    }
}
