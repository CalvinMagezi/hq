package example.hq.spike.bridge

import example.hq.spike.bridge.DeviceAppsRules.App
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DeviceAppsRulesTest {
    private val own = "online.agenthq.home"

    private fun names(json: String): List<String> {
        val a = JSONObject(json).getJSONArray("apps")
        return (0 until a.length()).map { a.getJSONObject(it).getString("name") }
    }

    @Test fun onlyRecentAndInstalledAreAskedFor() {
        assertEquals("recent", DeviceAppsRules.kindOf(" recent\n"))
        assertEquals("installed", DeviceAppsRules.kindOf("installed"))
        assertNull(DeviceAppsRules.kindOf("running"))
        assertNull(DeviceAppsRules.kindOf(""))
    }

    @Test fun aBankAWalletAPasswordManagerAndHqItselfNeverAppear() {
        val apps = listOf(
            App("com.example.maps", "Maps", 600_000), App("com.bigbank.mobile", "Big Bank", 900_000),
            App("com.mtn.momo", "MoMo", 900_000), App("com.bitwarden.app", "Bitwarden", 900_000),
            App(own, "AgentHQ", 900_000), App("com.example.notes", "Notes", 300_000),
        )
        assertEquals(listOf("Notes", "Maps").sorted(), names(DeviceAppsRules.recent(1, apps, own)).sorted())
        assertEquals(listOf("Maps", "Notes"), names(DeviceAppsRules.installed(1, apps, own)))
    }

    @Test fun recentIsMostTimeFirstWithMinutesAndUnderAMinuteIsLeftOut() {
        val apps = listOf(App("a.one", "One", 120_000), App("a.two", "Two", 3_600_000), App("a.three", "Three", 59_000))
        val json = DeviceAppsRules.recent(5, apps, own)
        assertEquals(listOf("Two", "One"), names(json))
        assertEquals(60, JSONObject(json).getJSONArray("apps").getJSONObject(0).getInt("minutes"))
        assertEquals("recent", JSONObject(json).getString("kind"))
        assertEquals(5L, JSONObject(json).getLong("at"))
    }

    @Test fun aNameLosesControlCharactersQuotesAreEscapedAndTheNameIsCut() {
        val json = DeviceAppsRules.installed(1, listOf(App("a.x", "Say \"hi\"\n\u0007"), App("a.y", "y".repeat(200))), own)
        val n = names(json)
        assertTrue(n.contains("Say \"hi\""))
        assertTrue(n.any { it.length == 60 })
        assertFalse(json.contains('\n'))
    }

    @Test fun theSamePackageNamedTwiceAndAnEmptyNameAreKeptOnce() {
        val json = DeviceAppsRules.installed(1, listOf(App("a.m", "Maps"), App("b.m", "maps"), App("c.n", "\n")), own)
        assertEquals(listOf("Maps"), names(json))
    }

    @Test fun installedIsAlphabeticalAndCapped() {
        val apps = (1..150).map { App("pkg.app$it", "App %03d".format(it)) }
        val n = names(DeviceAppsRules.installed(1, apps, own))
        assertEquals(DeviceAppsRules.MAX, n.size)
        assertEquals("App 001", n.first())
    }

    @Test fun aRefusalCarriesAReasonAndNoApps() {
        val j = JSONObject(DeviceAppsRules.refused("recent", 9, "needs_usage_access"))
        assertEquals("needs_usage_access", j.getString("why"))
        assertFalse(j.has("apps"))
    }
}
