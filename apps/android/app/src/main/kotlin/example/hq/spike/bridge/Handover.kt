package example.hq.spike.bridge

import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.util.Log
import example.hq.spike.AlertPoster
import example.hq.spike.HubService
import example.hq.spike.ui.firstrun.RestoreLogic
import example.hq.spike.ui.pairing.PairingActivity
import example.hq.spike.ui.pairing.PairingWords
import java.io.File
import java.io.IOException
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.withTimeoutOrNull

/** What a planned move came to. */
sealed interface MoveOutcome {
    data object Done : MoveOutcome
    /** [unchanged]: the other phone was not asked for anything yet, so the words can be put right and tried again. */
    class Failed(val reason: String, val unchanged: Boolean = false) : MoveOutcome
}

/**
 * A planned move of HQ between the two phones (`docs/plans/hub-follow-and-failover.md`, slice 8).
 *
 * The phone that wants HQ asks the one that holds it to let go ([move]). The holder turns its HQ down, takes a last backup while
 * nothing is writing, and answers ([respond]); then the asker fetches that backup and becomes the HQ ([Takeover.run]), and the old
 * holder shows the new one. No note written before the move is missing, and the two never run HQ at once. If any step before the
 * answer fails, the holder runs HQ again and nothing has moved.
 */
object Handover {
    private const val TAG = "Handover"
    private const val BACKUP_WAIT_MINUTES = 10L
    private const val ASK_WAIT_MS = 170_000L
    private const val COPY_WAIT_MS = 120_000L
    private const val FOLLOW_TRIES = 16
    private const val FOLLOW_EVERY_MS = 15_000L
    private const val MOVED_TAG = "hub-moved"
    private const val ADVICE_TAG = "hub-advice"

    // ---------------------------------------------------------------- the phone that holds HQ

    /** Answers a follower's ask, off the bridge's reading thread: the backup takes a while. */
    fun respond(context: Context) {
        val app = context.applicationContext
        Thread({
            val failure = letGo(app)
            BridgeSupervisor.send(BridgeWire.handoverReady(failure == null, failure.orEmpty()))
            if (failure == null) followTheNewHolder(app)
        }, "handover").apply { isDaemon = true }.start()
    }

    /** Null once HQ is turned down and a last backup is taken; otherwise why not, with HQ running again as it was. */
    private fun letGo(app: Context): String? {
        val mode = File(app.filesDir, "mode")
        if (!isActive(runCatching { mode.readText() }.getOrNull())) return "That phone is not running HQ."
        val failure = try {
            HubService.switchMode(app, false)
            if (!HubService.holdHq()) "HQ would not stop. Try again in a minute." else try { lastBackup(app) } finally { HubService.releaseHq() }
        } catch (e: IOException) {
            "HQ could not be turned down."
        }
        if (failure != null) runCatching { HubService.switchMode(app, true) }
        return failure
    }

    internal fun isActive(modeText: String?) = modeText?.trim() == "active"

    /** One backup with the key and folder this phone's backups already use, taken while HQ is stopped. Null when it worked. */
    private fun lastBackup(app: Context): String? {
        val home = File(app.filesDir, "hqhome")
        val lib = example.hq.spike.engine.HqBinary.current(app)
        val output = File(app.cacheDir, "handover-backup.txt")
        val pb = ProcessBuilder(listOf(lib.path, "backup", "create")).redirectErrorStream(true).redirectOutput(output)
        pb.environment().apply {
            clear()
            putAll(RestoreLogic.env(home.path, app.cacheDir.path, File(home, "config.yaml").path, System.getenv("ANDROID_ROOT"), System.getenv("ANDROID_DATA")))
            put("HQ_PROFILE", "mobile")
            put("HQ_VAULT_PATH", File(home, ".vault").path)
        }
        return try {
            val child = pb.start()
            child.outputStream.close()
            if (!child.waitFor(BACKUP_WAIT_MINUTES, TimeUnit.MINUTES)) {
                child.destroyForcibly()
                "The last backup took too long."
            } else if (child.exitValue() != 0) {
                RestoreLogic.reason(output.readLines().takeLast(8)).ifBlank { "The last backup could not be made. Are backups turned on there?" }
            } else {
                null
            }
        } catch (e: IOException) {
            "The last backup could not be started."
        } finally {
            runCatching { output.delete() }
        }
    }

    /**
     * After letting go, show the phone that took HQ. It may take a minute to be ready, so the ask is repeated until its HQ answers.
     * The only other paired phone is the one: with more than one, the owner picks.
     */
    private fun followTheNewHolder(app: Context) {
        val other = BridgeSupervisor.state.value.peers?.singleOrNull()?.id ?: return
        repeat(FOLLOW_TRIES) { n ->
            if (BridgeSupervisor.state.value.follow is FollowState.Showing) return
            if (n == 0) BridgeSupervisor.startFollowing(app, other) else BridgeSupervisor.send(BridgeWire.followRequest(other))
            try { Thread.sleep(FOLLOW_EVERY_MS) } catch (_: InterruptedException) { return }
        }
        Log.i(TAG, "the new holder did not answer; the owner can show it from Pair a device")
    }

    // ---------------------------------------------------------------- the phone that lost HQ without being asked

    /**
     * [peer] became the HQ while this phone was off or out of reach. Turns HQ down here if it runs, keeps one last backup of
     * anything only this phone had, records the claim and shows the other phone. The owner can turn HQ on again by hand; the
     * same claim does not turn it down twice.
     */
    fun stepAside(context: Context, peer: String, term: Long) {
        if (!BridgeSupervisor.isDeviceId(peer)) return
        val app = context.applicationContext
        Thread({
            if (isActive(runCatching { File(app.filesDir, "mode").readText() }.getOrNull())) {
                val backupFailure = try {
                    HubService.switchMode(app, false)
                    if (!HubService.holdHq()) "HQ would not stop." else try { lastBackup(app) } finally { HubService.releaseHq() }
                } catch (e: IOException) {
                    // Nothing is recorded, so the bridge says it again the next time it starts.
                    Log.w(TAG, "HQ could not be turned down after it moved")
                    return@Thread
                }
                tellMoved(app, backupFailure)
            }
            BridgeSupervisor.send(BridgeWire.hubYield(peer, term))
            if (BridgeSupervisor.followTarget(app) != peer) BridgeSupervisor.startFollowing(app, peer)
        }, "step-aside").apply { isDaemon = true }.start()
    }

    private fun tellMoved(app: Context, backupFailure: String?) {
        val body = if (backupFailure == null) PairingWords.MOVED_AWAY_BODY else "${PairingWords.MOVED_AWAY_NO_BACKUP} $backupFailure"
        runCatching {
            val notice = AlertPoster.simpleNotice(app, AlertPoster.NEEDS, PairingWords.MOVED_AWAY_TITLE, body, AlertPoster.open(app))
            app.getSystemService(NotificationManager::class.java).notify(MOVED_TAG, 0, notice)
        }
    }

    // ---------------------------------------------------------------- the phone that wants HQ

    /** Says that the shown HQ looks to need a move, with a tap that opens Pair a device where the buttons are. Withdrawn when it no longer does. */
    fun advise(context: Context, advice: BridgeEvent.HubAdvice) {
        val app = context.applicationContext
        runCatching {
            val notices = app.getSystemService(NotificationManager::class.java)
            if (advice.go == "none" || advice.text.isBlank()) {
                notices.cancel(ADVICE_TAG, 0)
                return
            }
            val open = Intent(app, PairingActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            val tap = PendingIntent.getActivity(app, 0, open, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
            notices.notify(ADVICE_TAG, 0, AlertPoster.simpleNotice(app, AlertPoster.NEEDS, PairingWords.ADVICE_TITLE, advice.text, tap))
        }
    }

    /**
     * Moves HQ here from the phone shown: ask it to let go, fetch its last backup, become the HQ with the words typed. [step] says
     * where it is, in plain words. The words are checked against the copy already held before the other phone is asked to do anything,
     * so a mistyped word cannot leave the owner with no HQ anywhere.
     */
    suspend fun move(context: Context, peerId: String, words: String, step: (String) -> Unit): MoveOutcome {
        val app = context.applicationContext
        step("Checking the backup words.")
        Takeover.checkWords(app, words)?.let { return MoveOutcome.Failed(it, unchanged = true) }
        step("Asking that phone to turn its HQ down and take a last backup.")
        BridgeSupervisor.resetHandover()
        if (!BridgeSupervisor.send(BridgeWire.handoverRequest(peerId))) return MoveOutcome.Failed("Pairing is off. Switch it on and try again.")
        val answer = withTimeoutOrNull(ASK_WAIT_MS) {
            BridgeSupervisor.state.first { it.handover is HandoverState.Granted || it.handover is HandoverState.Refused }.handover
        }
        when (answer) {
            null -> return MoveOutcome.Failed("That phone did not answer in time.")
            is HandoverState.Refused -> return MoveOutcome.Failed(answer.why)
            else -> Unit
        }
        step("Fetching its last backup.")
        val before = BridgeSupervisor.state.value.warm?.seq ?: 0
        BridgeSupervisor.send(BridgeWire.warmPull())
        val fresh = withTimeoutOrNull(COPY_WAIT_MS) { BridgeSupervisor.state.first { (it.warm?.seq ?: 0) > before }.warm }
        if (fresh == null || fresh.error != null) {
            // The other phone has let go: say plainly that HQ is on neither, and how to get it back.
            return MoveOutcome.Failed("That phone turned its HQ down, but its last backup could not be fetched" + (fresh?.error?.let { " ($it)" } ?: "") + ". Try \"Make this phone the HQ\" from Pair a device, or turn HQ back on there.")
        }
        step("Opening the backup and starting HQ here. This can take a minute.")
        return when (val r = Takeover.run(app, words, planned = true)) {
            TakeoverOutcome.Done -> MoveOutcome.Done
            is TakeoverOutcome.Failed -> MoveOutcome.Failed(r.reason + " The other phone has turned its HQ down; turn it back on there if this does not work.")
        }
    }
}
