package online.agenthq.home

import android.content.Context
import android.content.Intent
import java.io.File

private const val CONTROL_STOP_ACTION = "online.agenthq.app.action.CONTROL_STOP"

internal fun actingChipStop(acting: Boolean, onStop: () -> Unit): (() -> Unit)? =
    onStop.takeIf { acting }

/** Only a live answer counts: a remembered "acting" would offer to stop something long finished. */
internal fun HqFeed.isActing(): Boolean = phase == HqPhase.Live && state?.acting == true

/** The same Stop as on HQ's notice: every action ends and every phone switch goes off. */
internal fun Context.stopHqActing(): Boolean = runCatching {
    sendBroadcast(Intent(CONTROL_STOP_ACTION).setPackage(HQ_PACKAGE))
}.isSuccess

private fun mapped(phoneMode: String): Mode? = when (phoneMode) {
    "meeting" -> Mode.Meeting
    "focus" -> Mode.Focus
    else -> null
}

/**
 * The mode home should switch to when the phone's mode goes from [before] to [now], or null to leave
 * the owner's choice alone. Home returns to Normal only from a mode the phone had put it in.
 */
internal fun followedMode(before: String, now: String): Mode? = when {
    before == now -> null
    else -> mapped(now) ?: Mode.Normal.takeIf { mapped(before) != null }
}

/** The last phone mode home reacted to, kept so a restart does not undo a mode picked by hand. */
internal class PhoneModeStore(filesDir: File) {
    private val file = File(filesDir, "home-phone-mode.txt")

    fun load(): String = runCatching { file.readText().trim() }.getOrDefault("normal")

    @Synchronized
    fun save(mode: String): Boolean = runCatching { writeAtomically(file, mode) }.isSuccess
}
