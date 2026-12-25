package example.hq.spike.ui.chat

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import example.hq.spike.data.Instants
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import java.time.LocalDate
import java.time.ZoneId

/** When messages came in: a day label wherever the day changes, and the time of day under each one. */
object ChatDays {
    /**
     * [items], oldest first, with a label above the first message of each day, so a time of day always says which day it was.
     * The topics view already labels some days (above its cards); a label that would only repeat the day above is left out.
     */
    fun mark(items: List<ChatItem>, zone: ZoneId = ZoneId.systemDefault()): List<ChatItem> {
        val out = ArrayList<ChatItem>(items.size)
        var day: LocalDate? = null
        for (item in items) {
            val at = when (item) {
                is ChatItem.Bubble -> item.message.createdAt
                is ChatItem.Work -> item.messages.firstOrNull()?.createdAt
                is ChatItem.Day -> item.at
                else -> null
            }
            val here = Instants.parse(at)?.atZone(zone)?.toLocalDate()
            if (item is ChatItem.Day) {
                if (here != null && here == day) continue
            } else if (here != null && here != day) {
                out += ChatItem.Day("at:${item.key}", at.orEmpty())
            }
            day = here ?: day
            out += item
        }
        return out
    }

    /** The time shown under a message; blank for one still on its way, and for HQ's own notices, which carry none. */
    fun timeUnder(m: UiMessage, zone: ZoneId = ZoneId.systemDefault()): String =
        if (m.sending || m.queued || m.work.notice != null) "" else ChatTime.clock(m.createdAt, zone)
}

@Composable
internal fun MessageTime(m: UiMessage) {
    val time = ChatDays.timeUnder(m)
    if (time.isEmpty()) return
    Text(
        time, style = HqType.Caption, color = Mts.InkMuted,
        textAlign = if (m.speaker == Speaker.User) TextAlign.End else TextAlign.Start,
        modifier = Modifier.fillMaxWidth().padding(top = 2.dp),
    )
}
