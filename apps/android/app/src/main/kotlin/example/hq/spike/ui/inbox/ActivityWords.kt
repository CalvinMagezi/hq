package example.hq.spike.ui.inbox

import example.hq.spike.data.Instants
import example.hq.spike.ui.shell.Words

/** The words and counts of the history (Updates and Done) and of "While you were away". */
object ActivityWords {
    /** The updates still unread. An HQ that does not send the read flag leaves every update unread, so the count never reads zero by mistake. */
    fun unread(updates: List<InboxCard>): List<InboxCard> = if (updates.none { it.read != null }) updates else updates.filter { it.read == false }

    /** When the oldest of these arrived, as the screen says it ("8:00 AM", or a day for an older one); null when none carries a time. */
    fun since(w: Words, unread: List<InboxCard>): String? =
        unread.mapNotNull { Instants.parse(it.createdAt) }.minOrNull()?.let { w.clockOrDay(it) }

    /** What the person decided: the entries Done lists by day. */
    fun decided(done: List<DoneEntry>): List<DoneEntry> = done.filter { !it.expired }

    /** What HQ stopped waiting on by itself and keeps for 30 days; each can be restored. */
    fun gone(done: List<DoneEntry>): List<DoneEntry> = done.filter { it.expired }

    /** The Done pane has something to clear: the decided entries, or the ones HQ stopped waiting on. */
    fun canClear(done: List<DoneEntry>): Boolean = done.isNotEmpty()
}
