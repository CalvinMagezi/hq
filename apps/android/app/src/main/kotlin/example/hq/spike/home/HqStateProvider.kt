package example.hq.spike.home

import android.content.ContentProvider
import android.content.ContentValues
import android.database.Cursor
import android.database.MatrixCursor
import android.net.Uri

/** Read-only door to [HqState] for the HQ home screen. Android lets only apps signed with the same key through (see the manifest). */
class HqStateProvider : ContentProvider() {
    override fun onCreate() = true

    override fun query(uri: Uri, projection: Array<String>?, selection: String?, selectionArgs: Array<String>?, sortOrder: String?): Cursor {
        // Answer with what is saved now; the newer read follows and announces itself.
        if (uri.getQueryParameter("fresh") != null) HqStateFeed.launcherAsked()
        return MatrixCursor(arrayOf(COLUMN_JSON)).apply {
            addRow(arrayOf(HqStateStore.read(context!!).toJson()))
            setNotificationUri(context!!.contentResolver, HqStateStore.uri(context!!))
        }
    }

    override fun getType(uri: Uri) = "vnd.android.cursor.item/vnd.hq.state"
    override fun insert(uri: Uri, values: ContentValues?): Uri? = null
    override fun delete(uri: Uri, selection: String?, selectionArgs: Array<String>?) = 0
    override fun update(uri: Uri, values: ContentValues?, selection: String?, selectionArgs: Array<String>?) = 0

    companion object { const val COLUMN_JSON = "json" }
}
