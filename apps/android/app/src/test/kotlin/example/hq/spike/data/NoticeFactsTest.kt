package example.hq.spike.data

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** HQ's `notice_words` as the phone reads it: a label, a tier, and a wrist line, or nothing for an HQ that sends none. */
@RunWith(RobolectricTestRunner::class)
class NoticeFactsTest {
    @Test fun readsTheLabelTheTierAndTheWristLine() {
        val facts = NoticeFacts.parse(JSONObject("""{"label":"Merge pull requests","tier":"R2","wrist":{"line":"Merge pull requests. High risk, open on phone.","approve":false}}"""))!!
        assertEquals("Merge pull requests", facts.label)
        assertEquals("R2", facts.tier)
        assertEquals("Merge pull requests. High risk, open on phone.", facts.wristLine)
        assertFalse(facts.wristApprove)
    }

    @Test fun anApprovableAskSaysSo() {
        val facts = NoticeFacts.parse(JSONObject("""{"label":"Look at your calendar","tier":"R0","wrist":{"line":"x","approve":true}}"""))!!
        assertTrue(facts.wristApprove)
    }

    @Test fun theLockScreenMayAllowOnlyWhenHqSaysSo() {
        val yes = NoticeFacts.parse(JSONObject("""{"label":"Save a commit","tier":"R1","lock":{"allow":true}}"""))!!
        assertTrue(yes.lockAllow)
        assertFalse(NoticeFacts.parse(JSONObject("""{"label":"Save a commit","tier":"R1","lock":{"allow":false}}"""))!!.lockAllow)
        // An older HQ sends no `lock`: no button on a locked phone.
        assertFalse(NoticeFacts.parse(JSONObject("""{"label":"Save a commit","tier":"R1","wrist":{"line":"x","approve":true}}"""))!!.lockAllow)
    }

    @Test fun nothingOrNoLabelMeansNoFacts() {
        assertNull(NoticeFacts.parse(null))
        assertNull(NoticeFacts.parse(JSONObject("""{"tier":"R1"}""")))
        assertNull(NoticeFacts.parse(JSONObject("""{"label":"  ","tier":"R1"}""")))
    }

    @Test fun anUnknownTierCountsAsHighRiskAndAMissingWristIsLeftOut() {
        val facts = NoticeFacts.parse(JSONObject("""{"label":"A tool call","tier":"R9"}"""))!!
        assertEquals("R2", facts.tier)
        assertNull(facts.wristLine)
        assertFalse(facts.wristApprove)
    }
}
