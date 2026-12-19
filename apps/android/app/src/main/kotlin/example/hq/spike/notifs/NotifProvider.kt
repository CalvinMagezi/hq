package example.hq.spike.notifs

import android.app.KeyguardManager
import android.content.ContentProvider
import android.content.ContentValues
import android.content.Context
import android.database.Cursor
import android.database.MatrixCursor
import android.net.Uri
import android.os.Bundle
import example.hq.spike.control.ControlCore
import example.hq.spike.control.PhoneControl
import example.hq.spike.control.Rung

/**
 * The HQ home screen's door to the notifications held on this phone: `content://<appId>.notifs`. Only an app signed with the
 * same key may use it (the same signature permission as the HQ state). Nothing here leaves the phone; the launcher has no network.
 *
 *  - `status`: one row, whether the Small switches rung is on and whether Android's notification access is connected.
 *  - `counts`: one row per app, `pkg` and `n`. Always available while the rung is on, locked or not.
 *  - `rows`: the held notifications with their words, only while the phone is unlocked.
 *  - `call("reply")`, `call("mute")`, `call("unmute")`: reply in place, and the owner's per-app mute list.
 */
class NotifProvider : ContentProvider() {
    override fun onCreate() = true

    override fun query(uri: Uri, projection: Array<String>?, selection: String?, selectionArgs: Array<String>?, sortOrder: String?): Cursor {
        val c = context!!
        val on = rungOn(c)
        if (!on) NotifStore.clear()
        val cursor = when (uri.lastPathSegment) {
            "status" -> MatrixCursor(arrayOf("on", "listening")).apply {
                addRow(arrayOf<Any?>(if (on) 1 else 0, if (HqNotificationListener.instance != null) 1 else 0))
            }
            "counts" -> MatrixCursor(arrayOf("pkg", "n")).apply {
                if (on) refillIfEmpty()
                if (on) NotifStore.counts().forEach { (pkg, n) -> addRow(arrayOf<Any?>(pkg, n)) }
            }
            "rows" -> MatrixCursor(arrayOf("key", "pkg", "convo", "title", "text", "when", "can_reply")).apply {
                if (on && !locked(c)) {
                    refillIfEmpty()
                    NotifStore.rows().forEach { addRow(arrayOf<Any?>(it.key, it.pkg, it.convo, it.title, it.text, it.whenMs, if (it.canReply) 1 else 0)) }
                }
            }
            else -> throw IllegalArgumentException("unknown notifs path")
        }
        cursor.setNotificationUri(c.contentResolver, base(c))
        return cursor
    }

    /** A provider call is not covered by the manifest's read permission on every Android version, so the caller is checked here. */
    override fun call(method: String, arg: String?, extras: Bundle?): Bundle? {
        val c = context!!
        c.enforceCallingPermission(permission(c), "notifs")
        val out = Bundle()
        when (method) {
            "reply" -> {
                val outcome = if (!rungOn(c)) ReplyOutcome.NotAllowed
                else HqNotificationListener.instance?.reply(arg.orEmpty(), extras?.getString("text").orEmpty(), extras?.getString("request").orEmpty()) ?: ReplyOutcome.Failed
                out.putString("outcome", outcome.code)
            }
            "mute" -> out.putBoolean("ok", arg?.let { NotifMutes.mute(c, it) } ?: false)
            "unmute" -> out.putBoolean("ok", arg?.let { NotifMutes.unmute(c, it) } ?: false)
            else -> out.putString("outcome", "unknown_method")
        }
        return out
    }

    override fun getType(uri: Uri) = "vnd.android.cursor.dir/vnd.hq.notifs"
    override fun insert(uri: Uri, values: ContentValues?): Uri? = null
    override fun delete(uri: Uri, selection: String?, selectionArgs: Array<String>?) = 0
    override fun update(uri: Uri, values: ContentValues?, selection: String?, selectionArgs: Array<String>?) = 0

    private fun refillIfEmpty() { if (NotifStore.size() == 0) HqNotificationListener.instance?.rebuild() }

    companion object {
        private fun authority(c: Context) = "${c.packageName}.notifs"
        private fun permission(c: Context) = "${c.packageName}.permission.READ_STATE"
        private fun base(c: Context): Uri = Uri.parse("content://${authority(c)}")

        fun rungOn(c: Context): Boolean {
            PhoneControl.attach(c)
            return ControlCore.allows(PhoneControl.state(), Rung.Switches, System.currentTimeMillis())
        }

        private fun locked(c: Context) = c.getSystemService(KeyguardManager::class.java)?.isDeviceLocked ?: true

        /** Tells the launcher something changed. It carries no data. */
        fun changed(c: Context) = c.contentResolver.notifyChange(base(c), null)
    }
}
