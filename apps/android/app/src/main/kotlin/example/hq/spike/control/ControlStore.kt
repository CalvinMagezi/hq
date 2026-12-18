package example.hq.spike.control

import android.content.Context
import example.hq.spike.home.HqStateStore
import java.io.File

/** Keeps the control state in a private file. One writer at a time; a read also turns off what has run out. */
object ControlStore {
    private const val FILE = "control.json"

    @Synchronized
    fun read(c: Context, now: Long = System.currentTimeMillis()): ControlState = update(c, now) { it }

    /** Applies [change], then the expiry sweep, saves when something differs and tells the launcher. Returns the new state. */
    @Synchronized
    fun update(c: Context, now: Long = System.currentTimeMillis(), change: (ControlState) -> ControlState): ControlState {
        val file = File(c.filesDir, FILE)
        val old = file.takeIf { it.isFile }?.let { ControlWire.fromJson(it.readText()) } ?: ControlState()
        val next = ControlCore.sweep(change(old), now)
        if (next != old || !file.isFile) {
            val tmp = File(c.filesDir, "$FILE.tmp")
            tmp.writeText(ControlWire.toJson(next))
            check(tmp.renameTo(file)) { "could not save the control state" }
            HqStateStore.update(c) { it.copy(control = ControlWire.facts(next).copy(mode = it.control.mode)) }
        }
        return next
    }
}
