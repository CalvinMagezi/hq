package example.hq.spike.bridge

import android.os.FileObserver
import example.hq.spike.Bell
import java.io.File

/**
 * Rings [bell] the moment hq on this phone writes [name] into [dir]: that file is how it asks the app for something. The loops that answer used to
 * look for it every second, all day, and each look woke the processor.
 */
@Suppress("DEPRECATION") // The constructor that takes a File came with Android 10.
internal class HubAsk(dir: File, private val name: String, private val bell: Bell) : FileObserver(dir.path, CLOSE_WRITE or MOVED_TO) {
    override fun onEvent(event: Int, path: String?) {
        if (path == name) bell.ring()
    }

    companion object {
        /** The longest a loop goes without looking for itself, for a phone where the system would not watch the folder. */
        const val LOOK_MS = 60_000L
    }
}
