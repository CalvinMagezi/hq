package example.hq.spike.ui.firstrun

import example.hq.spike.bridge.FollowState
import example.hq.spike.bridge.JoinState
import example.hq.spike.ui.pairing.PairLink
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class JoinTest {
    private fun link(json: String) = "hqpair://ticket/" + java.util.Base64.getUrlEncoder().withoutPadding().encodeToString(json.toByteArray())

    @Test fun onlyACodeFromAddAPhoneIsTaken() {
        val a = link("""{"v":3,"k":"pair","show":true}""")
        val p = link("""{"v":3,"k":"pair"}""")
        val g = link("""{"v":3,"k":"provision"}""")
        assertEquals(JoinCode.Adds to a, JoinLogic.code("  $a\n"))
        assertEquals(JoinCode.PairsOnly, JoinLogic.code(p).first)
        assertEquals(JoinCode.Gift, JoinLogic.code(g).first)
        assertEquals(JoinCode.NotOurs, JoinLogic.code("https://example.com/x").first)
        assertEquals(JoinCode.NotOurs, JoinLogic.code(null).first)
        assertNull(JoinLogic.code(p).second)
    }

    @Test fun theShowHintIsReadFromTheTicket() {
        val a = PairLink.accept(link("""{"v":3,"k":"pair","show":true}"""))
        assertNotNull(a)
        assertTrue(PairLink.addsPhone(a!!))
        assertFalse(PairLink.addsPhone("hqpair://ticket/eyJ2IjozLCJrIjoicGFpciJ9"))
        assertFalse(PairLink.addsPhone("hqpair://ticket/not-base64-json-at-all"))
    }

    @Test fun everyRefusalSaysWhatToDoNext() {
        assertNull(JoinWords.refusal(JoinCode.Adds))
        for (c in listOf(JoinCode.NotOurs, JoinCode.Gift, JoinCode.PairsOnly)) {
            val line = JoinWords.refusal(c)!!
            assertTrue(c.name, line.contains("Add a phone"))
        }
    }

    @Test fun theScreenFollowsTheBridge() {
        val none = JoinUi()
        assertEquals(JoinPhase.Taking, JoinLogic.phase(none))
        assertEquals(JoinPhase.Connecting, JoinLogic.phase(none.copy(waiting = true)))
        assertEquals(JoinPhase.Connecting, JoinLogic.phase(none.copy(join = JoinState.Connecting)))
        assertEquals(JoinPhase.Digits("123456"), JoinLogic.phase(none.copy(join = JoinState.ShowDigits("123456", show = true))))
        assertEquals(JoinPhase.Failed("no"), JoinLogic.phase(none.copy(join = JoinState.Failed("no"))))
        val done = none.copy(join = JoinState.Done("a".repeat(64), "Hub", show = true))
        assertEquals(JoinPhase.Opening, JoinLogic.phase(done))
        assertEquals(JoinPhase.Opening, JoinLogic.phase(done.copy(follow = FollowState.Asking("a"))))
        assertEquals(JoinPhase.Ready, JoinLogic.phase(done.copy(follow = FollowState.Showing("a", 5690))))
        assertEquals(JoinPhase.OpenFailed("late"), JoinLogic.phase(done.copy(follow = FollowState.Failed("late"))))
    }

    @Test fun aPairingThatDoesNotShowAnHqIsNeverCalledDone() {
        val plainDone = JoinUi(join = JoinState.Done("a", "Hub", show = false))
        assertEquals(JoinPhase.Failed(JoinWords.NOT_ADD_CODE), JoinLogic.phase(plainDone))
    }

    @Test fun aRestartAfterPairingPicksUpWhereItWas() {
        val back = JoinUi(resumed = true)
        assertEquals(JoinPhase.Opening, JoinLogic.phase(back))
        assertEquals(JoinPhase.Ready, JoinLogic.phase(back.copy(follow = FollowState.Showing("a", 5690))))
    }

    @Test fun theStepIsSavedAndLeavesNoKeyToAsk() {
        assertEquals(Step.Join, Step.entries.first { it.name == "Join" })
        // A kill on the join screen resumes it even though the bridge made a key-less pairing.
        assertEquals(Step.Join, FirstRunLogic.decide(done = false, saved = Step.Join, hasModelKey = false, heardHqBefore = true))
        assertEquals(Step.Welcome, FirstRunLogic.back(Step.Join))
        assertNull(FirstRunLogic.decide(done = true, saved = Step.Join, hasModelKey = false, heardHqBefore = false))
    }

    @Test fun noDashesInWhatThePersonReads() {
        val lines = listOf(
            JoinWords.ENTRY, JoinWords.ENTRY_NOTE, JoinWords.TITLE, JoinWords.BODY, JoinWords.SCAN_HELP, JoinWords.DIGITS_TITLE, JoinWords.DIGITS_BODY,
            JoinWords.READY_TITLE, JoinWords.READY_BODY, JoinWords.NOT_ADD_CODE, JoinWords.GIFT_CODE, JoinWords.NOT_OURS, JoinWords.openFailed("It was slow."),
        )
        lines.forEach { assertFalse(it, it.contains('\u2014') || it.contains('\u2013')) }
    }
}
