package example.hq.spike.hotspot

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

@RunWith(RobolectricTestRunner::class)
class HotspotAskTest {
    @Test
    fun onlyTheThreeWordsAreHeard() {
        assertEquals("on", HotspotAsk.verbOf("on\n"))
        assertEquals("status", HotspotAsk.verbOf("status"))
        assertNull(HotspotAsk.verbOf("reboot"))
        assertNull(HotspotAsk.verbOf(""))
    }

    @Test
    fun theReplyNamesTheAskItAnswers() {
        val a = HotspotAsk.Answer(null, true, false, 71, true, HotspotRules.Wifi.None, 5L * 1024 * 1024)
        val o = JSONObject(HotspotAsk.body("on", 12, a))
        assertEquals("on", o.getString("verb"))
        assertEquals(12, o.getLong("at"))
        assertEquals(true, o.getBoolean("hotspot"))
        assertEquals("none", o.getString("wifi"))
        assertEquals(5, o.getLong("used_mb"))
        assertFalse(o.has("why"))
    }
}
