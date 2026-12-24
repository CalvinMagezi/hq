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
 * Makes this phone the one that runs HQ, from the copy it holds of the HQ it was showing: opens the newest copy with the backup
 * words the owner just typed, puts it in place of this phone's own vault, stops showing the other phone and starts HQ in full.
 * The words are used once and not kept (`docs/plans/hub-follow-and-failover.md`: keeping them in the Keystore needs a way to read a sealed
 * value back, which the key vault deliberately has not got). A failed restore leaves this phone's vault and the follow as they were.
 *
 * The restored copy is the other phone's, so `hq bridge take-over` first puts this phone's own pairings back into it, claims the next
 * term, and lets that phone show this HQ. When that phone is heard from again it sees the newer term and turns its own HQ down
 * ([Handover.stepAside]). Until then it may still be running, so the screen says to use this only when it is off.
 */
object Takeover {
    private const val WARM = "warm"
    private const val BACKUP_SUFFIX = ".hqbak"
    private const val VERIFY_WAIT_MINUTES = 10L
    private const val CLAIM_WAIT_MINUTES = 2L
    private const val WRONG_SECRET_EXIT = 3

    /** The newest held copy, or null when none has arrived. */
    fun newestCopy(context: Context): File? =
        File(File(context.filesDir, "hqhome"), WARM).listFiles { f -> f.isFile && f.name.endsWith(BACKUP_SUFFIX) }
            ?.maxByOrNull { it.lastModified() }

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
            val lib = File(app.applicationInfo.nativeLibraryDir, "libhq.so")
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
    internal fun claimArgs(lib: String, vault: String, hub: String?): List<String> =
        listOf(lib, "bridge", "take-over", "--from", vault) + if (hub != null) listOf("--hub", hub) else emptyList()

    /** Keeps this phone's pairings in [restored] and claims the next term. Null when it worked, otherwise why not. */
    private fun claim(app: Context, restored: File, hub: String?): String? {
        val home = File(app.filesDir, "hqhome")
        val lib = File(app.applicationInfo.nativeLibraryDir, "libhq.so")
        val output = File(app.cacheDir, "takeover-output.txt")
        val pb = ProcessBuilder(claimArgs(lib.path, File(home, ".vault").path, hub)).redirectErrorStream(true).redirectOutput(output)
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

    suspend fun run(context: Context, words: String): TakeoverOutcome {
        val copy = newestCopy(context) ?: return TakeoverOutcome.Failed("No copy of that HQ has arrived on this phone yet.")
        val app = context.applicationContext
        val hub = BridgeSupervisor.followTarget(app)
        return when (val r = Restore.run(context, Uri.fromFile(copy), BackupSecret.Words(words)) { restored -> claim(app, restored, hub) }) {
            is RestoreOutcome.Failed -> TakeoverOutcome.Failed(r.reason, unchanged = true)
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
}
