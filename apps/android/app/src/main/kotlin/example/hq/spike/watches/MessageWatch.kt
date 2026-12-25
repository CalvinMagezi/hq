package example.hq.spike.watches

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.net.Uri
import android.provider.ContactsContract
import example.hq.spike.notifs.NotifTap

/**
 * Matches text messages and app notifications against the watches that are on, here on the phone. It posts the notice with the
 * words itself and hands on only a watch's key: nothing in this file can reach the network or HQ (test WatchesBoundaryTest).
 *
 * [live] is the watches that are on. [run] moves work onto the watch thread. [fire] records that a watch happened and says whether
 * to tell the owner (it holds back a second firing within a minute).
 */
internal class MessageWatch(
    private val context: Context,
    private val live: () -> List<PhoneWatch>,
    private val run: (() -> Unit) -> Unit,
    private val fire: (String) -> Boolean,
) : NotifTap.Reader {
    /** Notifications already matched, so an app that posts the same one again does not ring twice. Hashes, in memory only. */
    private val seen = LinkedHashSet<String>()

    /** Takes each new notification from the listener while a watch needs it, and none otherwise. */
    fun listen(on: Boolean) {
        NotifTap.reader = if (on) this else null
    }

    override fun wants(pkg: String, label: String?): Boolean = live().any { w -> (w.rule as? PhoneRule.App)?.let { WatchRules.appNamed(it, pkg, label) } == true }

    override fun posted(key: String, pkg: String, label: String?, title: String?, text: String?) = run {
        if (seen.add("$key ${title.hashCode()} ${text.hashCode()}")) {
            while (seen.size > SEEN) seen.remove(seen.first())
            val detail = listOfNotNull(title, text).joinToString(": ")
            live().forEach { w ->
                val rule = w.rule as? PhoneRule.App ?: return@forEach
                if (WatchRules.appMatches(rule, pkg, label, title, text) && fire(w.key)) WatchNotices.happened(context, w, detail)
            }
        }
    }

    fun mayReadSms(): Boolean = context.checkSelfPermission(Manifest.permission.READ_SMS) == PackageManager.PERMISSION_GRANTED

    /** The id of the newest message there is, or 0 for an empty inbox; -1 when the inbox cannot be read. */
    fun newestSms(): Long = runCatching {
        context.contentResolver.query(INBOX, arrayOf("_id"), null, null, "_id DESC")?.use { if (it.moveToFirst()) it.getLong(0) else 0L } ?: -1L
    }.getOrDefault(-1L)

    /**
     * Looks at the messages that arrived after [seenId], oldest first, and returns the newest id looked at. A watch never matches a
     * message older than the tap that turned it on ([since]).
     */
    fun readSms(seenId: Long, since: (String) -> Long): Long {
        if (!mayReadSms()) return seenId
        var newest = seenId
        runCatching {
            context.contentResolver.query(INBOX, arrayOf("_id", "address", "body"), "_id > ?", arrayOf(seenId.toString()), "_id ASC")?.use { c ->
                var looked = 0
                while (looked < MAX_SMS && c.moveToNext()) {
                    looked++
                    val id = c.getLong(0)
                    newest = maxOf(newest, id)
                    val sender = c.getString(1).orEmpty()
                    val body = c.getString(2).orEmpty()
                    var name: String? = null
                    var lookedUp = false
                    live().forEach { w ->
                        val rule = w.rule as? PhoneRule.Sms ?: return@forEach
                        val from = since(w.key)
                        if (from < 0 || id <= from) return@forEach
                        if (rule.from != null && !lookedUp && !WatchRules.senderMatches(rule.from, sender, null)) {
                            name = contactName(sender)
                            lookedUp = true
                        }
                        if (WatchRules.smsMatches(rule, sender, name, body) && fire(w.key)) WatchNotices.happened(context, w, "${name ?: sender}: $body")
                    }
                }
            }
        }
        return newest
    }

    /** The contact saved under a number, when the owner let HQ read contacts. It stays on the phone. */
    private fun contactName(number: String): String? {
        if (context.checkSelfPermission(Manifest.permission.READ_CONTACTS) != PackageManager.PERMISSION_GRANTED) return null
        return runCatching {
            val uri = Uri.withAppendedPath(ContactsContract.PhoneLookup.CONTENT_FILTER_URI, Uri.encode(number))
            context.contentResolver.query(uri, arrayOf(ContactsContract.PhoneLookup.DISPLAY_NAME), null, null, null)?.use { if (it.moveToFirst()) it.getString(0) else null }
        }.getOrNull()
    }

    private companion object {
        val INBOX: Uri = Uri.parse("content://sms/inbox")
        /** At most this many messages in one look, so a restore that fills the inbox cannot hold the thread. */
        const val MAX_SMS = 200
        const val SEEN = 100
    }
}
