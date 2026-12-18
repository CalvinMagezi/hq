package example.hq.spike.usage

import android.content.ContentProvider
import android.content.ContentValues
import android.database.Cursor
import android.database.MatrixCursor
import android.net.Uri

/**
 * Read-only door for the HQ launcher's app suggestions: package ids and milliseconds, most used first. Android lets only apps
 * signed with the same key through (the manifest reuses the state provider's permission). The launcher has no internet, and
 * this app never sends what it reads: it is the owner's own screen time, shown on the owner's own phone.
 */
class UsageProvider : ContentProvider() {
    override fun onCreate() = true

    override fun query(uri: Uri, projection: Array<String>?, selection: String?, selectionArgs: Array<String>?, sortOrder: String?): Cursor {
        val out = MatrixCursor(arrayOf(COLUMN_PACKAGE, COLUMN_MS))
        Usage.forLauncher(context!!, MAX_ROWS).forEach { out.addRow(arrayOf(it.pkg, it.ms)) }
        return out
    }

    override fun getType(uri: Uri) = "vnd.android.cursor.dir/vnd.hq.usage"
    override fun insert(uri: Uri, values: ContentValues?): Uri? = null
    override fun delete(uri: Uri, selection: String?, selectionArgs: Array<String>?) = 0
    override fun update(uri: Uri, values: ContentValues?, selection: String?, selectionArgs: Array<String>?) = 0

    companion object {
        const val COLUMN_PACKAGE = "package"
        const val COLUMN_MS = "ms"
        const val MAX_ROWS = 12
    }
}
