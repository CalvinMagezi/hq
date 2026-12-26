package example.hq.spike.data

import android.content.Context
import java.io.File
import java.io.IOException

/**
 * The last list of what waits on the owner, as HQ sent it, so the inbox can show it the moment the app opens and not
 * after the first read is back. A card answered since then is refused by HQ and leaves at the next read.
 */
object InboxCache {
    private const val FILE = "inbox-pending.json"
    private var last: String? = null

    @JvmStatic
    @Synchronized
    fun save(c: Context, body: String) {
        if (body == last) return
        try {
            File(c.cacheDir, FILE).writeText(body)
            last = body
        } catch (e: IOException) {
            // Only a head start is lost; the next read asks HQ anyway.
        }
    }

    /** Null when nothing was kept or it cannot be read. */
    @Synchronized
    fun load(c: Context): HqClient.InboxList? {
        val file = File(c.cacheDir, FILE).takeIf { it.isFile } ?: return null
        return try {
            inboxList(file.readText())
        } catch (e: IOException) {
            null
        } catch (e: org.json.JSONException) {
            null
        }
    }
}
