package example.hq.spike.data

import example.hq.spike.ui.inbox.CardKind
import example.hq.spike.ui.inbox.InboxCard
import example.hq.spike.ui.inbox.InboxWords
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** The "Always allow pushing <destination>" offer on an approval card, and the list of learned rules. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class ApprovalRulesTest {
    private fun meta(rule: String) = JSONObject("""{"approval":{"tool":"host_run","args":"{}","rule":$rule}}""")

    private fun item(approval: HqClient.ApprovalFacts?) = HqClient.InboxItem(
        "val_1", "action_needed", "HQ wants to push", "x", "pending", "2026-12-01T12:00:00+00:00", null, null, null, listOf("approve", "reject"), approval = approval,
    )

    private fun card(rule: String?, kind: CardKind = CardKind.Approval, canAllow: Boolean = true): InboxCard =
        InboxWords.card(item(HqClient.ApprovalFacts("host_run", "{}", loses = false, verb = null, rule = rule))).copy(kind = kind, canAllow = canAllow)

    @Test fun aCardOffersTheRuleOnlyWhenHqSentOne() {
        // An HQ that sends only the destination offered pushes alone, so the words say so.
        assertEquals("pushing acme/widgets:feat-a", approvalFacts(meta("""{"project":"acme/widgets","destination":"acme/widgets:feat-a","shape":"git push"}"""))?.rule)
        assertEquals("git commit in /work/app on laptop", approvalFacts(meta("""{"project":"laptop:/work/app","destination":"git commit","shape":"workspace","what":"git commit in /work/app on laptop"}"""))?.rule)
        assertNull(approvalFacts(JSONObject("""{"approval":{"tool":"host_run","args":"{}"}}"""))?.rule)
        assertNull(approvalFacts(meta("null"))?.rule)
        assertNull(approvalFacts(meta("""{"project":"acme/widgets","destination":"  "}"""))?.rule)
        assertNull(approvalFacts(meta("""{"project":"acme/widgets","destination":null}"""))?.rule)
        assertNull(approvalFacts(meta("""{"project":"acme/widgets"}"""))?.rule)
    }

    @Test fun theReadFirstRuleAndHqsWordsAreReadFromTheApproval() {
        val a = approvalFacts(JSONObject("""{"approval":{"tool":"web_fetch","args":"{}","read_first":"outside_text","words":"Open https://a.example"}}"""))!!
        assertEquals("outside_text", a.readFirst)
        assertEquals(true, a.ruled)
        assertEquals("Open https://a.example", a.words)
        // HQ says there is nothing to read first: ruled, with no reason.
        val clear = approvalFacts(JSONObject("""{"approval":{"tool":"web_fetch","args":"{}","read_first":null}}"""))!!
        assertNull(clear.readFirst)
        assertEquals(true, clear.ruled)
        // An older HQ sends neither: the card keeps its old rule.
        val old = approvalFacts(JSONObject("""{"approval":{"tool":"web_fetch","args":"{}"}}"""))!!
        assertEquals(false, old.ruled)
        assertNull(old.words)
    }

    @Test fun theCardCarriesTheOfferFromTheItem() {
        assertEquals("acme/widgets:feat-a", InboxWords.card(item(HqClient.ApprovalFacts("host_run", "{}", false, null, rule = "acme/widgets:feat-a"))).rule)
        assertNull(InboxWords.card(item(HqClient.ApprovalFacts("host_run", "{}", false, null))).rule)
    }

    @Test fun theButtonShowsExactlyWhenTheCardOffersARule() {
        assertEquals("acme/widgets:feat-a", InboxWords.ruleDestination(card("acme/widgets:feat-a")))
        assertNull(InboxWords.ruleDestination(card(null)))
        // Not an approval, or not answerable here: no button.
        assertNull(InboxWords.ruleDestination(card("acme/widgets:feat-a", kind = CardKind.SignIn)))
        assertNull(InboxWords.ruleDestination(card("acme/widgets:feat-a", canAllow = false)))
        // The details page answers a card the list may not.
        assertEquals("acme/widgets:feat-a", InboxWords.ruleDestination(card("acme/widgets:feat-a", canAllow = false), onDetailsPage = true))
    }

    @Test fun theOfferIsWordedByHqAndAnOlderHqStillMeansAPush() {
        assertEquals("git commit in /work/app on laptop", ruleOffer(JSONObject("""{"rule":{"what":"git commit in /work/app on laptop","destination":"git commit"}}""")))
        assertEquals("pushing acme/widgets:feat-a", ruleOffer(JSONObject("""{"rule":{"destination":"acme/widgets:feat-a"}}""")))
        assertNull(ruleOffer(JSONObject("""{"rule":{"what":" ","destination":" "}}""")))
        assertNull(ruleOffer(JSONObject("""{}""")))
    }

    @Test fun theChoiceIsTheWordTheWebSends() = assertEquals("approve_rule", InboxWords.ALLOW_RULE_ACTION)

    @Test fun aPlainApproveAndDeclineAreUnchanged() {
        val plain = card(null)
        assertTrue(plain.canAllow)
        assertNull(plain.rule)
        assertFalse("approve" == InboxWords.ALLOW_RULE_ACTION)
    }

    @Test fun theRulesListReadsEveryField() {
        val rules = learnedRules(JSONObject("""{"rules":[{"id":3,"project":"acme/widgets","tool":"host_run","shape":"git push","destination":"acme/widgets:feat-a","created_at":100,"last_used_at":null,"expires_at":900,"uses":0},{"id":4,"destination":"acme/widgets:feat-b","created_at":1,"last_used_at":50,"expires_at":9}]}"""))!!
        assertEquals(LearnedRule(3, "acme/widgets:feat-a", 100, null, 900), rules[0])
        assertEquals(LearnedRule(4, "acme/widgets:feat-b", 1, 50, 9), rules[1])
    }

    @Test fun anEmptyListIsEmptyButAnUnreadableOneIsNeverEmpty() {
        assertEquals(emptyList<LearnedRule>(), learnedRules(JSONObject("""{"rules":[]}""")))
        assertNull(learnedRules(JSONObject("""{}""")))
        assertNull(learnedRules(JSONObject("""{"error":"nope"}""")))
        assertNull(learnedRules(JSONObject("""{"rules":[{"destination":"acme/widgets:a"}]}""")))
        assertNull(learnedRules(JSONObject("""{"rules":[{"id":1}]}""")))
        assertNull(learnedRules(JSONObject("""{"rules":["x"]}""")))
    }
}
