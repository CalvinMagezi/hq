package example.hq.spike.watches

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class WatchRulesTest {
    private val momo = "You have received UGX 150,000 from A. PERSON on 2026-12-24. New balance: UGX 2,400,000. Ref 12345678."

    @Test fun amountsLeaveOutBalancesAndFees() {
        assertEquals(listOf(150_000L), WatchRules.amounts(momo))
        assertEquals(listOf(5_000L), WatchRules.amounts("Sent 5,000/= to B. Fee: UGX 500. Bal UGX 1,000,000/="))
        assertEquals(listOf(20_000L), WatchRules.amounts("Paid Shs20,000. Charge UGX 390, tax UGX 100. Your balance is UGX90,000"))
        assertEquals(listOf(70L), WatchRules.amounts("You were paid $70.50"))
        assertEquals(emptyList<Long>(), WatchRules.amounts("Your code is 481920"))
    }

    @Test fun aLargeBalanceDoesNotRingAnAmountWatch() {
        val rule = PhoneRule.Sms("MTN", null, 200_000)
        assertFalse(WatchRules.smsMatches(rule, "MTNMobMoney", null, momo))
        assertTrue(WatchRules.smsMatches(rule.copy(minAmount = 150_000), "MTNMobMoney", null, momo))
    }

    @Test fun sendersMatchByNameNumberOrContact() {
        assertTrue(WatchRules.senderMatches("mtn mobmoney", "MTNMobMoney", null))
        assertTrue(WatchRules.senderMatches("0712 345678", "+256712345678", null))
        assertFalse(WatchRules.senderMatches("0712345678", "+256712345679", null))
        assertFalse(WatchRules.senderMatches("165", "1650", null))
        assertTrue(WatchRules.senderMatches("mum", "+256700000000", "Mum"))
        assertFalse(WatchRules.senderMatches("mum", "+256700000000", null))
    }

    @Test fun everyFilterThatIsGivenMustMatch() {
        val rule = PhoneRule.Sms("Umeme", "token", null)
        assertTrue(WatchRules.smsMatches(rule, "UMEME", null, "Your  TOKEN is ready"))
        assertFalse(WatchRules.smsMatches(rule, "UMEME", null, "Your bill is ready"))
        assertFalse(WatchRules.smsMatches(rule, "Other", null, "Your token is ready"))
    }

    @Test fun appRulesMatchByNameOrPackage() {
        val rule = PhoneRule.App("WhatsApp", "Jane", null)
        assertTrue(WatchRules.appMatches(rule, "com.whatsapp", "WhatsApp", "Jane Doe", "hello"))
        assertFalse(WatchRules.appMatches(rule, "com.whatsapp", "WhatsApp", "John", "hello Jane"))
        assertFalse(WatchRules.appMatches(rule, "org.example.mail", "Mail", "Jane", "hi"))
    }

    @Test fun aLowBatteryIsToldOnceUntilItRecovers() {
        val rule = PhoneRule.Battery(BatteryOn.Low, 20)
        var memory = BatteryMemory()
        fun read(percent: Int, plugged: Boolean): Boolean {
            val (happened, after) = WatchRules.battery(rule, percent, plugged, memory)
            memory = after
            return happened
        }
        assertTrue(read(19, false))
        assertFalse(read(18, false))
        assertFalse(read(22, false))
        assertFalse(read(19, false))
        assertFalse(read(60, true))
        assertTrue(read(20, false))
    }

    @Test fun theChargerWatchTellsOfAChangeNotOfTheFirstReading() {
        val rule = PhoneRule.Battery(BatteryOn.Unplugged, 20)
        val (first, plugged) = WatchRules.battery(rule, 80, true, BatteryMemory())
        assertFalse(first)
        assertTrue(WatchRules.battery(rule, 80, false, plugged).first)
        assertFalse(WatchRules.battery(rule, 80, false, BatteryMemory()).first)
    }

    private fun list(vararg rows: String) = """{"watches":[${rows.joinToString(",")}]}"""

    @Test fun onlyOpenPhoneRulesAreRead() {
        val body = list(
            """{"id":"a","status":"waiting_phone","title":"Pay","spec":{"kind":"sms","from":"MTN","min_amount":1000}}""",
            """{"id":"b","status":"watching","title":"Site","kind":"site"}""",
            """{"id":"c","status":"done","spec":{"kind":"battery","when":"low"}}""",
            """{"id":"d","status":"watching","spec":{"kind":"sms"}}""",
            """{"id":"e","status":"watching","spec":{"kind":"battery","when":"low"}}""",
        )
        val watches = WatchRules.parse(body, false)
        assertEquals(listOf("a", "e"), watches.map { it.key })
        assertEquals(PhoneRule.Sms("MTN", null, 1000), watches[0].rule)
        assertEquals(PhoneRule.Battery(BatteryOn.Low, 20), watches[1].rule)
        assertEquals(listOf("server:a", "server:e"), WatchRules.parse(body, true).map { it.key })
        assertEquals(emptyList<PhoneWatch>(), WatchRules.parse("not json", false))
        assertTrue(WatchRules.isList(list()))
        assertFalse(WatchRules.isList("<html>"))
        assertFalse(WatchRules.isList("""{"error":"no"}"""))
    }

    @Test fun aChangedRuleIsNotTheOneThatWasTurnedOn() {
        fun spec(json: String) = WatchRules.parse(list("""{"id":"a","status":"watching","spec":$json}"""), false).single().spec
        assertEquals(spec("""{"kind":"sms","from":"MTN"}"""), spec("""{"from":"MTN","kind":"sms"}"""))
        assertNotEquals(spec("""{"kind":"sms","from":"MTN"}"""), spec("""{"kind":"sms","contains":"code"}"""))
    }
}
