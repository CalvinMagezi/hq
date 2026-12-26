package online.agenthq.keys

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.util.AtomicFile
import java.io.File

/**
 * Watches the system clipboard while the keyboard is alive and keeps [history] in the app's private,
 * never backed up storage. HQ Keys has no network permission, so nothing here can leave the phone.
 */
internal class ClipboardKeeper(
    context: Context,
    private val inPasswordField: () -> Boolean,
    private val onChange: () -> Unit,
    private val now: () -> Long = System::currentTimeMillis,
) {
    private val manager = context.getSystemService(ClipboardManager::class.java)
    private val file = File(context.noBackupFilesDir, "clips")
    private val history = ClipHistory()
    private val listener = ClipboardManager.OnPrimaryClipChangedListener { read() }

    init {
        runCatching { if (file.exists()) history.load(AtomicFile(file).readFully().decodeToString()) }
        manager?.addPrimaryClipChangedListener(listener)
    }

    fun release() {
        manager?.removePrimaryClipChangedListener(listener)
    }

    /**
     * Picks up a copy made while the keyboard was not running. It waits while a password field is open: the
     * copy was not made there, and looking now would throw it away as if it had been.
     */
    fun catchUp() {
        // Asking when it was copied is cheaper than taking the whole copy again for every text box.
        val copiedAt = runCatching { manager?.primaryClipDescription }.getOrNull()?.timestamp
        if (copiedAt == null || history.hasSeen(copiedAt) || inPasswordField()) changed() else read()
    }

    /** Looks at what has just been put on the clipboard. */
    fun read() {
        // Android refuses the clipboard to a keyboard that is not the chosen one.
        val clip: ClipData = runCatching { manager?.primaryClip }.getOrNull() ?: return
        val description = clip.description
        val copiedAt = description.timestamp
        // Password managers mark their copies; the key is a constant from Android 13 and was in use before it.
        val sensitive = description.extras?.getBoolean("android.content.extra.IS_SENSITIVE") == true
        // Only plain text is read. A copied file or picture is left where it is.
        val text = if (clip.itemCount > 0) clip.getItemAt(0).text?.toString() else null
        if (sensitive || inPasswordField() || text == null) {
            history.skip(copiedAt)
        } else {
            history.offer(text, copiedAt, now())
        }
        changed()
    }

    fun list(): List<Clip> = history.list(now())

    fun fresh(): Clip? = history.fresh(now())

    fun pasted(clip: Clip) = history.pasted(clip.copiedAt)

    fun togglePin(text: String) {
        history.togglePin(text, now())
        changed()
    }

    fun remove(text: String) {
        history.remove(text)
        changed()
    }

    fun clear() {
        history.clear()
        changed()
    }

    private fun changed() {
        // Listing drops what has lapsed, so storage does not keep it either.
        history.list(now())
        if (history.changed) runCatching { writeWhole(file, history.save()) }
        onChange()
    }
}
