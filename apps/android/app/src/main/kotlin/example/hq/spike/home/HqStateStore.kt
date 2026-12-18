package example.hq.spike.home

import android.content.Context
import android.net.Uri
import java.io.File

/** Keeps the latest [HqState] in a private file and tells the launcher when it changes. One writer at a time. */
object HqStateStore {
    private const val FILE = "hqstate.json"

    fun uri(c: Context): Uri = Uri.parse("content://${c.packageName}.state/state")

    fun read(c: Context): HqState = File(c.filesDir, FILE).takeIf { it.isFile }?.let { HqState.fromJson(it.readText()) } ?: HqState()

    /** Applies [change] to the saved state, stamps the time and wakes readers, but only when something differs. */
    @Synchronized
    fun update(c: Context, nowMs: Long = System.currentTimeMillis(), change: (HqState) -> HqState) {
        val old = read(c)
        val next = change(old).copy(updatedAtMs = old.updatedAtMs)
        if (next == old && old.updatedAtMs != 0L) return
        val stamped = next.copy(updatedAtMs = nowMs)
        val tmp = File(c.filesDir, "$FILE.tmp")
        tmp.writeText(stamped.toJson())
        check(tmp.renameTo(File(c.filesDir, FILE))) { "could not save the HQ state" }
        c.contentResolver.notifyChange(uri(c), null)
    }
}
