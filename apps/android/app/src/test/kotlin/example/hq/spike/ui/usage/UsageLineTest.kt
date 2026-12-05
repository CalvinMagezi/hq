package example.hq.spike.ui.usage

import example.hq.spike.testing.testWords
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** One line under "HQ" in the Chat head, for each state the server can report for the service HQ answers with. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class UsageLineTest {
    @org.junit.Before fun english() = java.util.Locale.setDefault(java.util.Locale.ENGLISH)

    private val w = testWords()

    private fun settings(host: String, kind: String = "openai-compatible", localOnly: Boolean = false) = JSONObject(
        """{"model":{"active":"m","local_only":$localOnly},"backends":{"configured":true,"primary":"main","fallbacks":[],
        "entries":[{"name":"main","kind":"$kind","model":"m","endpoint_host":"$host","primary":true,"fallback_position":null}]}}""",
    )

    private fun row(status: String, provider: String = "null", today: Double = 0.0) =
        JSONObject("""{"backends":[{"backend":"main","status":"$status","provider":$provider,"ledger":{"today":$today,"week":0.0,"month":0.0}}]}""")

    private val openRouter = settings("openrouter.ai")
    private val withBalance = """{"balance":{"amount":12.4,"currency":"USD"},"spend":{"today":0.31},"limit_remaining":null}"""

    private fun budgets(period: String, pct: Int, state: String, spent: Double, limit: Double = 5.0, scope: String = "global") =
        JSONObject("""{"budgets":[{"name":"b","scope":"$scope","period":"$period","action":"notify","limit_usd":$limit,"spent_usd":$spent,"pct":$pct,"state":"$state"}]}""")

    private fun line(s: UsageSnapshot) = UsageWords.line(w, s)

    @Test fun okWithABalanceSaysWhatIsLeft() {
        val l = line(UsageSnapshot(settings = openRouter, providers = row("ok", withBalance)))!!
        assertEquals("OpenRouter \$12.40 left", l.text)
        assertEquals(LineTone.Good, l.tone)
        assertEquals(ChipTarget.AiService, l.target)
    }

    @Test fun aServiceThatAnswersButHasNothingLeftIsNotWorking() {
        val drained = """{"balance":{"amount":-1.2,"currency":"USD"},"spend":{"today":0.31},"limit_remaining":null}"""
        val l = line(UsageSnapshot(settings = openRouter, providers = row("empty", drained)))!!
        assertEquals("OpenRouter is out of credit", l.text)
        assertEquals(LineTone.Danger, l.tone)
        assertEquals("Out of credit", UsageWords.statusWords(w, "empty"))
        val chip = UsageWords.chip(w, UsageSnapshot(settings = openRouter, providers = row("empty", drained)))!!
        assertEquals(ChipTone.Exceeded, chip.tone)
    }

    @Test fun okWithOnlyASpendSaysWhatItCostToday() {
        val s = settings("api.deepseek.com")
        assertEquals("DeepSeek \$0.42 today", line(UsageSnapshot(settings = s, providers = row("ok", today = 0.42)))!!.text)
    }

    @Test fun okWithNothingToShowSaysTheServiceIsWorking() {
        val l = line(UsageSnapshot(settings = openRouter, providers = row("ok")))!!
        assertEquals("OpenRouter · Working", l.text)
        assertEquals(LineTone.Good, l.tone)
    }

    @Test fun aSubscriptionSaysRequestsLeftWhenThePlanIsMetered() {
        val s = settings("api.githubcopilot.com")
        val copilot = JSONObject("""{"active":true,"quota":{"entitlement":1500,"remaining":912,"overage_permitted":false},"burn":{"windows":[]}}""")
        val l = line(UsageSnapshot(settings = s, providers = row("subscription"), copilot = copilot))!!
        assertEquals("Copilot 912 left", l.text)
        assertEquals(LineTone.Good, l.tone)
    }

    @Test fun aSubscriptionThatIsNotMeteredSaysSubscription() {
        val s = settings("api.githubcopilot.com")
        assertEquals("Copilot · Subscription", line(UsageSnapshot(settings = s, providers = row("subscription"), copilot = JSONObject("""{"active":false}""")))!!.text)
    }

    @Test fun aCopilotPlanWithNothingLeftIsPastItsLimit() {
        val s = settings("api.githubcopilot.com")
        val spent = JSONObject("""{"active":true,"quota":{"entitlement":1500,"remaining":0,"overage_permitted":false},"burn":{"windows":[]}}""")
        val l = line(UsageSnapshot(settings = s, providers = row("subscription"), copilot = spent))!!
        assertEquals("Copilot limit reached", l.text)
        assertEquals(LineTone.Danger, l.tone)
        // A plan that bills the overage keeps going, so it is not a limit.
        val overage = JSONObject("""{"active":true,"quota":{"entitlement":1500,"remaining":0,"overage_permitted":true},"burn":{"windows":[]}}""")
        assertEquals("Copilot 0 left", line(UsageSnapshot(settings = s, providers = row("subscription"), copilot = overage))!!.text)
    }

    @Test fun noKeyIsSaidEvenWhenSomethingWasSpent() {
        val l = line(UsageSnapshot(settings = settings("api.deepseek.com"), providers = row("no_key", today = 0.42)))!!
        assertEquals("DeepSeek · No key set", l.text)
        assertEquals(LineTone.Warn, l.tone)
    }

    @Test fun anUnreadableServiceIsSaidAsSuch() {
        val l = line(UsageSnapshot(settings = openRouter, providers = row("error")))!!
        assertEquals("OpenRouter · Usage not readable", l.text)
        assertEquals(LineTone.Warn, l.tone)
    }

    @Test fun aRefusedBalanceReadFallsBackToTheSpendAndOtherwiseSaysSo() {
        assertEquals("OpenRouter · Balance not readable", line(UsageSnapshot(settings = openRouter, providers = row("refused")))!!.text)
        val l = line(UsageSnapshot(settings = openRouter, providers = row("refused", today = 0.3)))!!
        assertEquals("OpenRouter \$0.30 today", l.text)
        assertEquals(LineTone.Good, l.tone)
    }

    @Test fun aLedgerOnlyServiceReadsWorkingNotTheLongUsagePageSentence() {
        val l = line(UsageSnapshot(settings = settings("api.anthropic.com"), providers = row("ledger_only")))!!
        assertEquals("Anthropic · Working", l.text)
        assertEquals("Anthropic \$0.80 today", line(UsageSnapshot(settings = settings("api.anthropic.com"), providers = row("ledger_only", today = 0.8)))!!.text)
    }

    @Test fun aModelOnThePhoneHasNoCost() {
        assertEquals("This phone · no cost", line(UsageSnapshot(settings = settings("127.0.0.1")))!!.text)
        assertEquals("This phone · no cost", line(UsageSnapshot(settings = settings("openrouter.ai", localOnly = true)))!!.text)
        assertEquals("This phone · no cost", line(UsageSnapshot(settings = openRouter, providers = row("local")))!!.text)
    }

    @Test fun aBudgetCloseToItsLimitSaysWhatIsLeftOfThePeriod() {
        val day = line(UsageSnapshot(settings = openRouter, providers = row("ok", withBalance), budgets = budgets("day", 85, "warning", spent = 4.25)))!!
        assertEquals("OpenRouter \$0.75 left today", day.text)
        assertEquals(LineTone.Warn, day.tone)
        assertEquals(ChipTarget.Spending, day.target)
        assertEquals("OpenRouter \$1.00 left this week", line(UsageSnapshot(settings = openRouter, budgets = budgets("week", 80, "warning", spent = 4.0)))!!.text)
        assertEquals("OpenRouter \$0.25 left this month", line(UsageSnapshot(settings = openRouter, budgets = budgets("month", 95, "warning", spent = 4.75)))!!.text)
    }

    @Test fun aBudgetPastItsLimitSaysSoInRed() {
        val l = line(UsageSnapshot(settings = openRouter, providers = row("ok", withBalance), budgets = budgets("day", 120, "exceeded", spent = 6.0)))!!
        assertEquals("OpenRouter limit reached", l.text)
        assertEquals(LineTone.Danger, l.tone)
        assertEquals(ChipTarget.Spending, l.target)
    }

    @Test fun aBudgetOnOneServiceNamesThatService() {
        val l = line(UsageSnapshot(settings = openRouter, budgets = budgets("day", 120, "exceeded", spent = 6.0, scope = "provider:anthropic")))!!
        assertEquals("Anthropic limit reached", l.text)
    }

    @Test fun aBudgetThatIsFineDoesNotHideTheBalance() {
        assertEquals("OpenRouter \$12.40 left", line(UsageSnapshot(settings = openRouter, providers = row("ok", withBalance), budgets = budgets("day", 20, "ok", spent = 1.0)))!!.text)
    }

    @Test fun withNoOrderTheLineStillNamesTheServicesTheServerListed() {
        val none = JSONObject("""{"backends":{"configured":false}}""")
        val p = JSONObject("""{"backends":[{"backend":"openrouter","status":"ok","provider":$withBalance,"ledger":{"today":0.3}}]}""")
        assertEquals("OpenRouter \$12.40 left", line(UsageSnapshot(settings = none, providers = p))!!.text)
    }

    @Test fun nothingKnownMeansNoLine() {
        assertNull(line(UsageSnapshot()))
        assertNull(line(UsageSnapshot(settings = openRouter)))
    }
}
