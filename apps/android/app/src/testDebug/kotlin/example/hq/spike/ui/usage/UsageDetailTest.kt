package example.hq.spike.ui.usage

import example.hq.spike.testing.testWords
import java.time.Instant
import java.time.ZoneId
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** What the usage sheet says, read only from what the usage routes answered; a figure with no source is left out. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class UsageDetailTest {
    @org.junit.Before fun english() = java.util.Locale.setDefault(java.util.Locale.ENGLISH)

    private val w = testWords()
    private val now = Instant.parse("2026-12-03T06:00:00Z")
    private val midnight = Instant.parse("2026-12-04T00:00:00Z").epochSecond
    private val kampala = ZoneId.of("Africa/Kampala")

    private fun settings(host: String = "openrouter.ai", model: String = "Claude Sonnet", localOnly: Boolean = false, name: String = "main") = JSONObject(
        """{"model":{"active":"$model","local_only":$localOnly},"backends":{"configured":true,"entries":[
        {"name":"$name","kind":"openai-compatible","model":"m","endpoint_host":"$host","primary":true,"fallback_position":null}]}}""",
    )

    private fun row(status: String, provider: String = "null", ledger: String = """{"today":0.0,"week":0.0,"month":0.0}""", name: String = "main") =
        JSONObject("""{"backends":[{"backend":"$name","status":"$status","provider":$provider,"ledger":$ledger}]}""")

    private val rich = """{"balance":{"amount":12.4,"currency":"USD"},"spend":{"today":0.84,"week":4.1,"month":11.6}}"""

    private fun day(spent: Double, pct: Int, state: String = "ok", limit: Double = 5.0, scope: String = "global", resets: Long? = midnight, period: String = "day"): JSONObject {
        val at = if (resets == null) "" else ",\"resets_at\":$resets"
        return JSONObject("""{"budgets":[{"name":"b","scope":"$scope","period":"$period","limit_usd":$limit,"spent_usd":$spent,"pct":$pct,"state":"$state"$at}]}""")
    }

    private fun detail(s: UsageSnapshot, zone: ZoneId = kampala) = UsageSheetWords.detail(w, s, now, zone)

    @Test fun theBoardsSheetIsReadFromTheRoutes() {
        val d = detail(UsageSnapshot(settings(), row("ok", rich), null, day(0.84, 17)))!!
        assertEquals("OpenRouter", d.provider)
        assertEquals("Claude Sonnet", d.model)
        assertEquals("\$12.40", d.left)
        assertEquals("left", d.leftWords)
        assertNull(d.status)
        assertEquals(listOf("Today" to "\$0.84", "This week" to "\$4.10", "This month" to "\$11.60"), d.spent.map { it.label to it.amount })
        assertNull(d.spentNote)
        val limit = d.limit!!
        assertEquals("Daily limit \$5.00", limit.title)
        assertEquals("\$0.84 used", limit.used)
        assertEquals(0.17f, limit.fraction, 0.001f)
        assertEquals("17 percent of the daily limit used", limit.meter)
        assertEquals(LineTone.Good, limit.tone)
        assertEquals("Within the limit · resets in 18 h", limit.stand)
        assertEquals("Limits reset at midnight UTC, which is ${w.clock(Instant.ofEpochSecond(midnight), kampala)} in Kampala.", limit.reset)
    }

    @Test fun theModelIsTheOneHqAnswersWithAndFallsBackToTheFirstInTheOrder() {
        val s = settings().also { it.getJSONObject("model").remove("active") }
        assertEquals("m", detail(UsageSnapshot(s, row("ok", rich)))!!.model)
    }

    @Test fun aServiceThatGivesNoSpendIsShownFromHqsOwnRecordAndSaysSo() {
        val ledger = """{"today":0.42,"week":1.9,"month":6.3}"""
        val d = detail(UsageSnapshot(settings("api.deepseek.com", "deepseek-chat"), row("ledger_only", ledger = ledger)))!!
        assertEquals("DeepSeek", d.provider)
        assertNull(d.left)
        assertEquals(listOf("\$0.42", "\$1.90", "\$6.30"), d.spent.map { it.amount })
        assertEquals("From HQ's own record of what it sent.", d.spentNote)
        assertEquals("The service does not report a balance", d.status)
    }

    @Test fun aSpendFigureTheProviderLeavesOutIsLeftOutHereToo() {
        val provider = """{"balance":{"amount":3.0,"currency":"USD"},"spend":{"today":0.5,"week":null,"month":null}}"""
        val d = detail(UsageSnapshot(settings(), row("ok", provider, ledger = """{"today":9.0,"week":9.0,"month":9.0}""")))!!
        assertEquals(listOf("Today" to "\$0.50"), d.spent.map { it.label to it.amount })
        // The ledger is not mixed in: the provider spoke, so its figures are the only ones.
        assertNull(d.spentNote)
    }

    @Test fun aRowTheServerDidNotSendHasNoSpentFigures() {
        val d = detail(UsageSnapshot(settings = settings()))!!
        assertTrue(d.spent.isEmpty())
        assertNull(d.spentNote)
        assertNull(d.left)
    }

    @Test fun aBalanceInAnotherCurrencyKeepsItsCode() {
        val provider = """{"balance":{"amount":9.5,"currency":"EUR"},"spend":null}"""
        assertEquals("9.50 EUR", detail(UsageSnapshot(settings(), row("ok", provider)))!!.left)
    }

    @Test fun theCopilotPlanCountsRequestsAndHasNoSpent() {
        val copilot = JSONObject("""{"active":true,"quota":{"entitlement":1500,"remaining":912,"overage_permitted":false},"burn":{"windows":[]}}""")
        val d = detail(UsageSnapshot(settings("api.githubcopilot.com"), row("subscription", ledger = """{"today":1.0,"week":1.0,"month":1.0}"""), copilot))!!
        assertEquals("GitHub Copilot", d.provider)
        assertEquals("912", d.left)
        assertEquals("requests left", d.leftWords)
        assertTrue(d.spent.isEmpty())
    }

    @Test fun aModelOnThePhoneHasNoBalanceNoSpendAndNoBar() {
        val d = detail(UsageSnapshot(settings("localhost:11434", "llama3", localOnly = true), row("local"), null, day(0.0, 0)))!!
        assertTrue(d.local)
        assertEquals("This phone", d.provider)
        assertEquals("llama3", d.model)
        assertEquals("The model runs on this phone, so nothing is billed.", d.localNote)
        assertNull(d.left)
        assertTrue(d.spent.isEmpty())
        assertNull(d.limit)
    }

    @Test fun aMissingKeySaysSoInPlaceOfABalance() {
        val d = detail(UsageSnapshot(settings(), row("no_key")))!!
        assertNull(d.left)
        assertEquals("No key set", d.status)
    }

    @Test fun theBalanceStaysWhenTheStatusWouldHaveSaidWorking() {
        assertNull(detail(UsageSnapshot(settings(), row("ok", rich)))!!.status)
    }

    // ---------------------------------------------------------------- the daily limit

    @Test fun closeToTheLimitReadsAmberAndPastItReadsRed() {
        val warn = detail(UsageSnapshot(settings(), row("ok", rich), null, day(4.25, 85, "warning")))!!.limit!!
        assertEquals(LineTone.Warn, warn.tone)
        assertEquals("Past your warning point · resets in 18 h", warn.stand)
        val over = detail(UsageSnapshot(settings(), row("ok", rich), null, day(6.0, 120, "exceeded")))!!.limit!!
        assertEquals(LineTone.Danger, over.tone)
        assertEquals("Limit reached · resets in 18 h", over.stand)
        // The bar stops at full, the words say how far over.
        assertEquals(1f, over.fraction, 0f)
        assertEquals("120 percent of the daily limit used", over.meter)
    }

    @Test fun onlyADailyLimitMakesABar() {
        val week = detail(UsageSnapshot(settings(), row("ok", rich), null, day(2.0, 10, period = "week")))!!
        assertNull(week.limit)
        assertNull(detail(UsageSnapshot(settings(), row("ok", rich), null, JSONObject("""{"budgets":[]}""")))!!.limit)
        assertNull(detail(UsageSnapshot(settings(), row("ok", rich)))!!.limit)
    }

    @Test fun theLimitOnAllSpendingWinsOverOneForTheService() {
        val both = JSONObject(
            """{"budgets":[
            {"scope":"provider:main","period":"day","limit_usd":2,"spent_usd":1.5,"pct":75,"state":"ok","resets_at":$midnight},
            {"scope":"global","period":"day","limit_usd":5,"spent_usd":0.84,"pct":17,"state":"ok","resets_at":$midnight}]}""",
        )
        assertEquals("Daily limit \$5.00", detail(UsageSnapshot(settings(), row("ok", rich), null, both))!!.limit!!.title)
        val own = day(1.5, 75, scope = "provider:main", limit = 2.0)
        assertEquals("Daily limit \$2.00", detail(UsageSnapshot(settings(), row("ok", rich), null, own))!!.limit!!.title)
        val other = day(1.5, 75, scope = "provider:elsewhere", limit = 2.0)
        assertNull(detail(UsageSnapshot(settings(), row("ok", rich), null, other))!!.limit)
    }

    @Test fun aLimitWithNoResetTimeSaysWhereItStandsAndNothingAboutTheReset() {
        val l = detail(UsageSnapshot(settings(), row("ok", rich), null, day(0.84, 17, resets = null)))!!.limit!!
        assertEquals("Within the limit", l.stand)
        assertNull(l.reset)
    }

    @Test fun aResetThatIsNotMidnightUtcIsNotCalledThat() {
        val l = detail(UsageSnapshot(settings(), row("ok", rich), null, day(0.84, 17, resets = midnight + 3600)))!!.limit!!
        assertNull(l.reset)
    }

    @Test fun theTimeLeftReadsInHoursThenDays() {
        val soon = UsageSheetWords.detail(w, UsageSnapshot(settings(), row("ok", rich), null, day(0.84, 17)), Instant.parse("2026-12-03T23:40:00Z"), kampala)!!
        assertEquals("Within the limit · resets in under 1 h", soon.limit!!.stand)
    }

    // ---------------------------------------------------------------- the reset sentence

    @Test fun theResetIsNamedInTheOwnersLocalTimeAndCity() {
        val at = Instant.ofEpochSecond(midnight)
        assertEquals("Limits reset at midnight UTC, which is ${w.clock(at, kampala)} in Kampala.", UsageSheetWords.resetWords(w, at, kampala))
        val buenosAires = ZoneId.of("America/Argentina/Buenos_Aires")
        assertEquals("Limits reset at midnight UTC, which is ${w.clock(at, buenosAires)} in Buenos Aires.", UsageSheetWords.resetWords(w, at, buenosAires))
    }

    @Test fun onUtcItselfOrAZoneWithNoCityTheResetIsOnlyNamedInUtc() {
        val at = Instant.ofEpochSecond(midnight)
        assertEquals("Limits reset at midnight UTC.", UsageSheetWords.resetWords(w, at, ZoneId.of("UTC")))
        assertEquals("Limits reset at midnight UTC.", UsageSheetWords.resetWords(w, at, ZoneId.of("+03:00")))
        // London keeps UTC in winter and is an hour ahead in summer.
        assertEquals("Limits reset at midnight UTC.", UsageSheetWords.resetWords(w, at, ZoneId.of("Europe/London")))
        val summer = Instant.parse("2026-07-04T00:00:00Z")
        assertTrue(UsageSheetWords.resetWords(w, summer, ZoneId.of("Europe/London")).endsWith("in London."))
    }

    @Test fun aZoneNamesItsCity() {
        assertEquals("Kampala", UsageSheetWords.city(kampala))
        assertEquals("Buenos Aires", UsageSheetWords.city(ZoneId.of("America/Argentina/Buenos_Aires")))
        assertNull(UsageSheetWords.city(ZoneId.of("UTC")))
    }

    // ---------------------------------------------------------------- nothing known, and the menu

    @Test fun withNoRouteAnsweredThereIsNoSheet() {
        assertNull(detail(UsageSnapshot()))
    }

    @Test fun aLimitAloneStillMakesASheetForHq() {
        val d = detail(UsageSnapshot(budgets = day(0.84, 17)))!!
        assertEquals("HQ", d.provider)
        assertNull(d.left)
        assertNotNull(d.limit)
    }

    @Test fun theMoreMenuSaysWhatIsLeftBesideSpending() {
        val withBalance = detail(UsageSnapshot(settings(), row("ok", rich)))
        assertEquals("\$12.40 left", UsageSheetWords.menuHint(w, withBalance))
        val copilot = JSONObject("""{"active":true,"quota":{"entitlement":1500,"remaining":912},"burn":{"windows":[]}}""")
        assertEquals("912 left", UsageSheetWords.menuHint(w, detail(UsageSnapshot(settings("api.githubcopilot.com"), row("subscription"), copilot))))
        assertNull(UsageSheetWords.menuHint(w, detail(UsageSnapshot(settings(), row("no_key")))))
        assertNull(UsageSheetWords.menuHint(w, null))
    }

    @Test fun theFixturesReadAsTheBoardDraws() {
        val open = detail(snapshotFixture("openrouter")!!)!!
        assertEquals("\$12.40", open.left)
        assertEquals("\$0.84 used", open.limit!!.used)
        assertEquals(LineTone.Warn, detail(snapshotFixture("budget")!!)!!.limit!!.tone)
        assertEquals(LineTone.Danger, detail(snapshotFixture("exceeded")!!)!!.limit!!.tone)
        assertTrue(detail(snapshotFixture("local")!!)!!.local)
        assertEquals("912", detail(snapshotFixture("copilot")!!)!!.left)
        assertEquals("DeepSeek", detail(snapshotFixture("today")!!)!!.provider)
        assertNull(snapshotFixture("none"))
    }

    @Test fun everySentenceOfTheSheetIsPlainAndShort() {
        val banned = listOf("backend", "config", "yaml", "harness", "provider:", "model:")
        val every = listOf("openrouter", "budget", "exceeded", "today", "local", "copilot").mapNotNull { name -> detail(snapshotFixture(name)!!) }
        val words = every.flatMap { d ->
            listOfNotNull(d.provider, d.model, d.left, d.leftWords, d.status, d.spentNote, d.localNote, d.limit?.title, d.limit?.used, d.limit?.stand, d.limit?.reset, d.limit?.meter) +
                d.spent.flatMap { listOf(it.label, it.amount) }
        }
        for (text in words) {
            assertFalse(text, banned.any { text.contains(it, ignoreCase = true) })
            assertFalse(text, text.contains(";") || text.contains("—"))
            text.split(Regex("(?<=[.!?])\\s+")).forEach { assertTrue(it, it.trim().split(Regex("\\s+")).size <= 15) }
        }
    }

    @Test fun eachModelSaysWhatItReadAndWrote() {
        val providers = JSONObject(
            """{"backends":[],"models":[{"model":"big-model","calls":4,"input_tokens":8400000000,"output_tokens":27100000,"cache_read_tokens":6888000000},
            {"model":"small-model","calls":1,"input_tokens":0,"output_tokens":950,"cache_read_tokens":0}]}""",
        )
        val d = detail(UsageSnapshot(settings = settings("opencode.ai", "big-model"), providers = providers))!!
        assertEquals(listOf("big-model", "small-model"), d.models.map { it.model })
        assertEquals("8.4B in, 82% of it from cache, 27.1M out", d.models[0].line)
        assertEquals("0 in, 0% of it from cache, 950 out", d.models[1].line)
    }

    @Test fun opencodeGoAllowanceWindowsRenderAllThreeAndTightestChip() {
        val provider = """{"balance":null,"spend":null,"limit_remaining":null,"windows":[
            {"name":"rolling","used_percent":12,"resets_at":"2026-10-14T11:00:00Z"},
            {"name":"weekly","used_percent":85,"resets_at":"2026-10-19T00:00:00Z"},
            {"name":"monthly","used_percent":40,"resets_at":"2026-11-01T00:00:00Z"}
        ]}"""
        val snap = UsageSnapshot(
            settings = settings("opencode.ai", "deepseek-v4.1-flash"),
            providers = row("ok", provider),
        )
        val d = detail(snap)!!
        assertEquals("OpenCode Go", d.provider)
        assertEquals(listOf("5 hours", "Week", "Month"), d.windows.map { it.label })
        assertEquals(listOf("12% used", "85% used", "40% used"), d.windows.map { it.used })
        assertEquals(listOf(LineTone.Good, LineTone.Warn, LineTone.Good), d.windows.map { it.tone })
        assertTrue(d.windows.all { it.reset != null })

        val chip = UsageWords.chip(testWords(), snap)!!
        assertEquals("OpenCode Go 85%", chip.label)
        assertEquals(ChipTone.Warning, chip.tone)
    }
}
