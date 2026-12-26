package example.hq.spike.ui.screenwatch

import example.hq.spike.ui.webhost.WebHost
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ScreenWatchLogicTest {
    @Test
    fun theLatestScreenIsReadAndNothingWhenNoneIsInUse() {
        val said = JSONObject(
            """{"screens":[{"id":"desk/R1","host":"desk","phone":"R1","who":"HQ","step":"Clicking","before":"Looking at the screen",
               "click":[0.25,0.5],"display":1,"seq":4,"quiet_in_ms":90000},{"id":"other","host":"other"}]}""",
        )
        val seen = ScreenWatchLogic.parse(said)!!
        assertEquals("desk/R1", seen.id)
        assertEquals("R1", seen.phone)
        assertEquals(0.25f to 0.5f, seen.click)
        assertEquals(1, seen.display)
        assertEquals(90_000L, seen.quietMs)
        assertNull(ScreenWatchLogic.parse(JSONObject("""{"screens":[]}""")))
        assertNull(ScreenWatchLogic.parse(JSONObject("{}")))
        val bare = ScreenWatchLogic.parse(JSONObject("""{"screens":[{"id":"d","host":"d","who":"HQ","step":"Typing"}]}"""))!!
        assertNull(bare.phone)
        assertNull(bare.before)
        assertNull(bare.click)
        assertNull(bare.display)
    }

    @Test
    fun aLookIsAskedTheDataSavingWayAndPaced() {
        val seen = ScreenWatchLogic.parse(JSONObject("""{"screens":[{"id":"d","host":"d","who":"HQ","step":"Typing"}]}"""))!!
        val ask = ScreenWatchLogic.look(seen, null)
        assertEquals(800, ask.getInt("max_width"))
        assertEquals(35, ask.getInt("quality"))
        assertEquals(false, ask.has("since"))
        assertEquals("e1", ScreenWatchLogic.look(seen, "e1").getString("since"))
        assertEquals(600L, ScreenWatchLogic.gapMs(live = true, unchanged = false, bytes = 100))
        assertEquals(2_000L, ScreenWatchLogic.gapMs(live = true, unchanged = false, bytes = 120_000))
        assertEquals(1_200L, ScreenWatchLogic.gapMs(live = false, unchanged = true, bytes = 0))
    }

    @Test
    fun takingOverOpensTheScreenPageOnThatScreen() {
        assertEquals("/screen?on=desk%2FR1&embed=1", WebHost.screenEntry("desk/R1"))
    }
}
