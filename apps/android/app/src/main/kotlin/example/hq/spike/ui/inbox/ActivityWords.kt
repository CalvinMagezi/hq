package example.hq.spike.ui.inbox

import example.hq.spike.R
import example.hq.spike.data.Instants
import example.hq.spike.ui.shell.Words

/** The first rows of an unread list for the "While you were away" card, and how many more there are. */
data class AwayRows(val rows: List<InboxCard>, val more: Int)

/** The words and counts of Activity (Updates and Done) and of the "While you were away" card. */
object ActivityWords {
    /** The card shows this many rows, then "and N more". */
    const val AWAY_ROWS = 3

    /** The updates still unread. An HQ that does not send the read flag leaves every update unread, so the count never reads zero by mistake. */
    fun unread(updates: List<InboxCard>): List<InboxCard> = if (updates.none { it.read != null }) updates else updates.filter { it.read == false }

    /** The first [limit] unread rows and the number left over. */
    fun awayRows(unread: List<InboxCard>, limit: Int = AWAY_ROWS): AwayRows = AwayRows(unread.take(limit), (unread.size - limit).coerceAtLeast(0))

    /** When the oldest unread update arrived, as the card says it ("8:00 AM", or a day for an older one); null when none carries a time. */
    fun since(w: Words, unread: List<InboxCard>): String? =
        unread.mapNotNull { Instants.parse(it.createdAt) }.minOrNull()?.let { w.clockOrDay(it) }

    /** "3 updates since 8:00 AM"; without a time, only the count. */
    fun awayLine(w: Words, unread: List<InboxCard>): String {
        val since = since(w, unread)
        return if (since == null) w.n(R.plurals.activity_away_count, unread.size, unread.size) else w.n(R.plurals.activity_away_line, unread.size, unread.size, since)
    }

    /** What the person decided: the entries Done lists by day. */
    fun decided(done: List<DoneEntry>): List<DoneEntry> = done.filter { !it.expired }

    /** What HQ stopped waiting on by itself and keeps for 30 days; each can be restored. */
    fun gone(done: List<DoneEntry>): List<DoneEntry> = done.filter { it.expired }

    /** The Done pane has something to clear: the decided entries, or the ones HQ stopped waiting on. */
    fun canClear(done: List<DoneEntry>): Boolean = done.isNotEmpty()
}
