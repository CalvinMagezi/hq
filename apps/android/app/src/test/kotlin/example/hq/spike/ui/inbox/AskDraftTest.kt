package example.hq.spike.ui.inbox

import example.hq.spike.data.AskOption
import example.hq.spike.data.AskQuestion
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AskDraftTest {
    private val single = AskQuestion(
        "next", "Next step", "What next?", false,
        listOf(AskOption("a", "Start 023", recommended = true), AskOption("b", "Review 019 first"), AskOption("c", "Stop here")),
    )
    private val multi = AskQuestion(
        "where", "Where", "Which repos?", true,
        listOf(AskOption("hq", "hq", recommended = true), AskOption("ek", "ekyuma", recommended = true), AskOption("x", "other")),
    )
    private val qs = listOf(single, multi)

    @Test fun hqPickIsChosenFirst() {
        val d = AskDrafts.initial(qs)
        assertEquals(listOf("a"), d.getValue("next").picked)
        assertEquals(listOf("hq", "ek"), d.getValue("where").picked)
    }

    @Test fun aSingleQuestionSwapsAndOtherClearsThePick() {
        var d = AskDrafts.initial(qs)
        d = AskDrafts.pickOption(d, single, "b")
        assertEquals(listOf("b"), d.getValue("next").picked)
        d = AskDrafts.pickOther(d, single)
        assertEquals(AskPick(emptyList(), other = true, text = ""), d.getValue("next"))
        d = AskDrafts.pickOption(d, single, "c")
        assertFalse(d.getValue("next").other)
        assertEquals(listOf("c"), d.getValue("next").picked)
    }

    @Test fun aMultiQuestionTogglesAndKeepsItsPicksBesideOther() {
        var d = AskDrafts.initial(qs)
        d = AskDrafts.pickOption(d, multi, "hq")
        assertEquals(listOf("ek"), d.getValue("where").picked)
        d = AskDrafts.pickOther(d, multi)
        assertTrue(d.getValue("where").other)
        assertEquals(listOf("ek"), d.getValue("where").picked)
    }

    @Test fun sendWaitsForAPickOrWordsUnderOther() {
        var d = AskDrafts.initial(qs)
        assertTrue(AskDrafts.ready(qs, d))
        d = AskDrafts.pickOther(d, single)
        assertFalse(AskDrafts.ready(qs, d))
        d = AskDrafts.typeOther(d, "next", "   ")
        assertFalse(AskDrafts.ready(qs, d))
        d = AskDrafts.typeOther(d, "next", "Wait until Monday")
        assertTrue(AskDrafts.ready(qs, d))
        assertFalse(AskDrafts.ready(emptyList(), d))
    }

    @Test fun theAnswerCarriesIdsAndTheOwnersWordsTrimmedAtTheEdges() {
        var d = AskDrafts.pickOther(AskDrafts.initial(qs), single)
        d = AskDrafts.typeOther(d, "next", "  Do 023 only, skip 024  ")
        val out = AskDrafts.answers(qs, d)
        val next = out.getJSONObject("next")
        assertEquals(0, next.getJSONArray("options").length())
        assertEquals("Do 023 only, skip 024", next.getString("other"))
        val where = out.getJSONObject("where")
        assertEquals("hq", where.getJSONArray("options").getString(0))
        assertTrue(where.isNull("other"))
    }

    @Test fun wordsTypedUnderOtherAreDroppedOnceOtherIsClosed() {
        var d = AskDrafts.typeOther(AskDrafts.pickOther(AskDrafts.initial(qs), single), "next", "stale")
        d = AskDrafts.pickOption(d, single, "a")
        assertTrue(AskDrafts.answers(qs, d).getJSONObject("next").isNull("other"))
    }

    @Test fun otherTextIsCutAtTheServersLimit() {
        val d = AskDrafts.typeOther(AskDrafts.initial(qs), "next", "x".repeat(900))
        assertEquals(AskDrafts.MAX_OTHER, d.getValue("next").text.length)
    }

    @Test fun aNoticeButtonAnswersOneQuestionAndATypedReplyOnlyOther() {
        val quick = AskDrafts.quickAnswers("next", "a").getJSONObject("next")
        assertEquals("a", quick.getJSONArray("options").getString(0))
        assertTrue(quick.isNull("other"))
        assertNull(AskDrafts.otherAnswers("next", "   "))
        val typed = AskDrafts.otherAnswers("next", " later please ")!!.getJSONObject("next")
        assertEquals(0, typed.getJSONArray("options").length())
        assertEquals("later please", typed.getString("other"))
    }

    @Test fun theConfirmingLineNamesWhatWasChosen() {
        var d = AskDrafts.initial(qs)
        d = AskDrafts.typeOther(d, "where", "and docs")
        assertEquals("Start 023, hq, ekyuma, and docs", AskDrafts.words(qs, d))
    }
}
