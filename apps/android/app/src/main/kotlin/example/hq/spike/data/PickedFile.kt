package example.hq.spike.data

import android.content.ContentResolver
import android.net.Uri
import android.provider.OpenableColumns
import android.util.Log
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** What the app that holds a file says about it. [size] is -1 when it does not say. */
class PickedFile(val name: String, val size: Long, val mime: String)

/**
 * Asks about a file from another app, off the screen's thread: a cloud drive can take seconds to say what a file is called.
 * An app that refuses or fails is no reason to close HQ: the file keeps the end of its address as a name, and the upload then says what went wrong.
 */
suspend fun ContentResolver.describeFile(uri: Uri): PickedFile = withContext(Dispatchers.IO) {
    val unnamed = uri.lastPathSegment ?: "file"
    try {
        val mime = getType(uri).orEmpty()
        query(uri, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)?.use { c ->
            if (c.moveToFirst()) PickedFile(c.getString(0) ?: unnamed, if (c.isNull(1)) -1L else c.getLong(1), mime) else null
        } ?: PickedFile(unnamed, -1L, mime)
    } catch (e: RuntimeException) {
        Log.w("hq-files", "a file could not be described: " + e.javaClass.simpleName)
        PickedFile(unnamed, -1L, "")
    }
}
