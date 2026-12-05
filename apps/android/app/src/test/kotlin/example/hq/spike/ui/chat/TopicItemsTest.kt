package example.hq.spike.ui.chat

import example.hq.spike.data.StoredMessage
import example.hq.spike.data.TopicItem
import example.hq.spike.data.TopicRef
import java.time.ZoneOffset
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class TopicItemsTest {
    private val rent = TopicRef("t1", "rent", "Rent")
    private val utc = ZoneOffset.UTC

    private fun ui(id: String, at: String = "2026-12-04T10:00:00Z", speaker: Speaker = Speaker.User) = UiMessage(id, speaker, "text $id", createdAt = at)
    private fun stored(id: String) = StoredMessage(id, "main", "user", "text $id", "2026-12-04T10:00:00Z", emptyList(), false)
    private fun msg(id: String) = TopicItem.Msg("m:$id", stored(id), null)
    private fun card(fold: String, last: String = "2026-12-04T10:55:00Z", first: String = "a", end: String = "b") =
        TopicItem.Card("card:$fold", rent, fold, 12, first, end, 1, "Landlord replied", false, false, "2026-12-04T11:00:00Z", last)

    private fun kinds(list: List<ChatItem>) = list.map {
        when (it) {
            is ChatItem.Bubble -> "m:" + it.message.id
            is ChatItem.Work -> "work"
            is ChatItem.Topic -> it.item.itemId
            is ChatItem.Day -> "day"
            is ChatItem.Fold -> "fold"
        }
    }

    @Test fun noItemsIsTheFlatChatExactly() {
        val msgs = listOf(ui("a"), ui("b"))
        assertEquals(kinds(WorkRows.build(msgs)), kinds(TopicItems.build(msgs, emptyList(), utc)))
    }

    @Test fun aCardStandsBetweenTheMessagesAroundItWithADayLabelAboveIt() {
        val msgs = listOf(ui("a"), ui("z"))
        val out = TopicItems.build(msgs, listOf(msg("a"), card("f1"), msg("z")), utc)
        assertEquals(listOf("m:a", "day", "card:f1", "m:z"), kinds(out))
    }

    @Test fun oneDayLabelPerDayNotPerCard() {
        val items = listOf(card("f1"), card("f2", last = "2026-12-04T12:00:00Z"), card("f3", last = "2026-12-03T12:00:00Z"))
        val out = TopicItems.build(emptyList(), items, utc)
        assertEquals(listOf("day", "card:f1", "card:f2", "day", "card:f3"), kinds(out))
    }

    @Test fun aMessageTheListDoesNotHoldYetFollowsAtTheEnd() {
        val out = TopicItems.build(listOf(ui("a"), ui("new")), listOf(msg("a"), card("f1")), utc)
        assertEquals(listOf("m:a", "day", "card:f1", "m:new"), kinds(out))
    }

    @Test fun anItemListedTwiceIsDrawnOnce() {
        val out = TopicItems.build(emptyList(), listOf(card("f1"), card("f1")), utc)
        assertEquals(2, out.size)
    }

    @Test fun theItemThatStandsForAHiddenMessageIsFoundByItsIdOrItsEnds() {
        val list = TopicItems.build(listOf(ui("z")), listOf(card("f1", first = "a", end = "b"), msg("z")), utc)
        assertEquals(1, TopicItems.indexOfItem(list, "card:f1"))
        assertTrue(WorkRows.indexOfMessage(list, "a") >= 0)
        assertTrue(WorkRows.indexOfMessage(list, "b") >= 0)
        assertEquals(-1, WorkRows.indexOfMessage(list, "middle"))
        assertEquals(WorkRows.indexOfMessage(list, "z"), TopicItems.indexOfItem(list, "m:z"))
    }

    @Test fun theFoldLineStandsRightUnderTheNewestCardFoldedWhileAway() {
        val items = listOf(card("f1"), card("f2", last = "2026-12-04T12:00:00Z"), msg("z"))
        val folds = AwayFolds(2, 3_840_000, listOf(1L, 2L), true, "card:f2")
        val out = TopicItems.build(listOf(ui("z")), items, utc, folds)
        assertEquals(listOf("day", "card:f1", "card:f2", "fold", "m:z"), kinds(out))
    }

    @Test fun anOlderPageJoinsAboveWithoutRepeatingWhatIsHeld() {
        val merged = TopicItems.prepend(listOf(card("f0"), card("f1")), listOf(card("f1"), card("f2")))
        assertEquals(listOf("card:f0", "card:f1", "card:f2"), merged.map { it.itemId })
        assertEquals(listOf("card:f1", "card:f2", "card:f3"), TopicItems.append(listOf(card("f1"), card("f2")), listOf(card("f2"), card("f3"))).map { it.itemId })
    }
}
