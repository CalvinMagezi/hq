package example.hq.spike.ui.chat

import org.junit.Assert.assertEquals
import org.junit.Test
import java.time.ZoneId
import java.time.ZoneOffset

class MessageTimesTest {
    private val zone: ZoneId = ZoneOffset.ofHours(3)
    private fun said(id: String, at: String) = ChatItem.Bubble(UiMessage(id, Speaker.User, id, createdAt = at))
    private fun shape(items: List<ChatItem>) = items.map { if (it is ChatItem.Day) "day" else it.key }

    @Test
    fun `a day is labelled once, at its first message, in the phone's own zone`() {
        // 22:00 and 23:00 UTC on the 23rd are both already the 24th at UTC+3.
        val items = listOf(said("a", "2026-12-23T12:00:00+00:00"), said("b", "2026-12-23T22:00:00+00:00"), said("c", "2026-12-23T23:00:00+00:00"))
        assertEquals(listOf("day", "a", "day", "b", "c"), shape(ChatDays.mark(items, zone)))
    }

    @Test
    fun `a day the topics view labelled already is not said twice, and an untimed message starts none`() {
        val items = listOf(said("a", ""), said("b", "2026-12-24T08:00:00+00:00"), ChatItem.Day("day:card", "2026-12-24T09:00:00+00:00"), said("c", "2026-12-24T10:00:00+00:00"))
        assertEquals(listOf("a", "day", "b", "c"), shape(ChatDays.mark(items, zone)))
    }

    @Test
    fun `a message on its way shows no time yet`() {
        val sent = UiMessage("a", Speaker.User, "hi", createdAt = "2026-12-24T08:05:00+00:00")
        assertEquals("11:05", ChatDays.timeUnder(sent, zone))
        assertEquals("", ChatDays.timeUnder(sent.copy(sending = true), zone))
        assertEquals("", ChatDays.timeUnder(sent.copy(createdAt = ""), zone))
    }
}
