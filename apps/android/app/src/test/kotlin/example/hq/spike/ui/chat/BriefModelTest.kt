package example.hq.spike.ui.chat

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class BriefModelTest {
    private val body = """{"brief":{"id":"brf_1","slot":"evening","day":"2026-12-17","state":"new","brief":{
        "headline":"2 need you, 2 could run tonight","suggestions":2,
        "groups":[
          {"section":"needs_you","more":0,"rows":[{"key":"a","text":"2 requests wait, the oldest 3 days","open":"inbox","start":null}]},
          {"section":"tonight","more":1,"rows":[
            {"key":"c","text":"T-7 Tidy the notes","open":null,"start":"T-7"},
            {"key":"d","text":"T-8 Rename the exports","open":null,"start":"T-8"}]}]}}}"""

    @Test fun parseReadsTheCardAndWhatItOffersToStart() {
        val b = Briefs.parse(body)!!
        assertEquals("brf_1", b.id)
        assertEquals("evening", b.slot)
        assertEquals(2, b.groups.size)
        assertEquals(listOf("T-7", "T-8"), b.offered)
        assertEquals(1, b.groups[1].more)
    }

    @Test fun noBriefABadBodyOrAnEmptyCardGivesNone() {
        assertNull(Briefs.parse("""{"brief":null}"""))
        assertNull(Briefs.parse(""))
        assertNull(Briefs.parse("not json"))
        assertNull(Briefs.parse("""{"brief":{"id":"x","slot":"noon","brief":{"headline":"h","groups":[]}}}"""))
        assertNull(Briefs.parse("""{"brief":{"id":"x","slot":"morning","brief":{"headline":"","groups":[]}}}"""))
        assertNull(Briefs.parse("""{"brief":{"id":"x","slot":"morning","brief":{"headline":"h","groups":[{"section":"due","rows":[]}]}}}"""))
    }

    @Test fun theBigButtonStartsAtMostThreeTasks() {
        val rows = (1..5).map { BriefRow("k$it", "T-$it", "T-$it") }
        val b = Brief("id", "evening", "h", listOf(BriefGroup("tonight", rows, 0)))
        assertEquals(listOf("T-1", "T-2", "T-3"), Briefs.startIds(b))
    }

    @Test fun onlyAPlainTapCanBeUndone() {
        assertTrue(Briefs.canUndo(BriefReceipt.Acked))
        assertTrue(Briefs.canUndo(BriefReceipt.Snoozed))
        assertTrue(Briefs.canUndo(BriefReceipt.Skipped))
        assertFalse(Briefs.canUndo(BriefReceipt.Started))
        assertFalse(Briefs.canUndo(BriefReceipt.Tomorrow))
        assertFalse(Briefs.canUndo(BriefReceipt.Dismissed))
        assertFalse(Briefs.canUndo(BriefReceipt.Parked))
    }

    @Test fun aRowKeepsItsOneTapAction() {
        val body = """{"brief":{"id":"x","slot":"morning","brief":{"headline":"h","groups":[{"section":"stuck","rows":[
            {"key":"stale:4:2","text":"4 tasks sat","act":"park_stale"},{"key":"k","text":"plain"}]}]}}}"""
        val rows = Briefs.parse(body)!!.groups.single().rows
        assertEquals("park_stale", rows[0].act)
        assertNull(rows[1].act)
    }

    @Test fun aRefusalIsSaidInHqsWordsAndACardThatIsOverIsReadAgain() {
        assertEquals("Those tasks are not on this brief.", Briefs.whyFailed(400, "Those tasks are not on this brief."))
        assertNull(Briefs.whyFailed(0, null))
        assertNull(Briefs.whyFailed(500, "database is locked"))
        assertTrue(Briefs.isOver(409))
        assertTrue(Briefs.isOver(404))
        assertFalse(Briefs.isOver(400))
        assertEquals(example.hq.spike.data.ChatEvent.BriefsChanged, example.hq.spike.data.ChatEvent.parse("""{"type":"briefs:change"}"""))
    }

    @Test fun skipTodayIsOnTheCardOpenOrClosed() {
        for (open in listOf(false, true)) for (canStart in listOf(false, true)) {
            val foot = Briefs.foot(open, canStart)
            assertEquals("open=$open start=$canStart", 1, foot.count { it == Briefs.Foot.Skip })
            assertEquals(Briefs.Foot.Skip, foot.last())
            assertEquals(if (canStart) Briefs.Foot.Start else Briefs.Foot.GotIt, foot.first())
            assertTrue(Briefs.Foot.Details in foot)
        }
    }

    @Test fun theClosedCardKeepsStartDetailsAndSkipAndOpeningAddsGotItAndLater() {
        assertEquals(listOf(Briefs.Foot.Start, Briefs.Foot.Details, Briefs.Foot.Skip), Briefs.foot(false, true))
        assertEquals(
            listOf(Briefs.Foot.Start, Briefs.Foot.Details, Briefs.Foot.GotIt, Briefs.Foot.Snooze, Briefs.Foot.Skip),
            Briefs.foot(true, true),
        )
        assertEquals(listOf(Briefs.Foot.GotIt, Briefs.Foot.Details, Briefs.Foot.Snooze, Briefs.Foot.Skip), Briefs.foot(true, false))
    }

    private val live = Briefs.parse(body)
    private val idle = ChatUiState(connected = true, brief = live)

    @Test fun anIdleConnectedChatShowsTheBrief() {
        assertTrue(Briefs.shows(idle, hasApproval = false, hasProblemBar = false))
    }

    @Test fun nothingToShowMeansTheSlotIsLeftToTheOthers() {
        assertFalse(Briefs.shows(ChatUiState(connected = true), hasApproval = false, hasProblemBar = false))
    }

    @Test fun anApprovalAProblemATypedDraftOrNoConnectionKeepsItAway() {
        assertFalse(Briefs.shows(idle, hasApproval = true, hasProblemBar = false))
        assertFalse(Briefs.shows(idle, hasApproval = false, hasProblemBar = true))
        assertFalse(Briefs.shows(idle.copy(draft = "hello"), hasApproval = false, hasProblemBar = false))
        assertFalse(Briefs.shows(idle.copy(connected = false), hasApproval = false, hasProblemBar = false))
    }

    @Test fun theLineAfterATapShowsEvenThoughTheBriefIsGone() {
        val after = ChatUiState(connected = true, briefReceipt = BriefReceiptState(BriefReceipt.Acked, "brf_1"))
        assertTrue(Briefs.shows(after, hasApproval = false, hasProblemBar = false))
    }

    @Test fun aBriefTakesTheSlotFromThePillsButNotFromAnOffer() {
        assertEquals(SlotItem.Brief, ChatSlot.pick(false, null, null, null, hasNow = true, asking = false, hasBrief = true))
        assertEquals(SlotItem.Now, ChatSlot.pick(false, null, null, null, hasNow = true, asking = false, hasBrief = false))
        assertEquals(SlotItem.Approval, ChatSlot.pick(true, null, null, null, hasNow = true, asking = false, hasBrief = true))
        assertEquals(SlotItem.None, ChatSlot.pick(false, null, null, null, hasNow = false, asking = true, hasBrief = true))
    }
}
