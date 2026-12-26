package example.hq.spike.ui.pairing

import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Column
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import example.hq.spike.bridge.SiteInfo
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class SiteRowTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test fun aWebsiteIsPublishedOnlyAfterItsNameAndTheOwnersYes() {
        var served: Pair<String, Int>? = null
        rule.setContent { HqTheme { Column { SiteRow(null, onServe = { name, port -> served = name to port }, onStop = {}) } } }
        rule.onNodeWithTag("site-on").performClick()
        rule.onNodeWithTag("site-yes").assertIsNotEnabled()
        rule.onNodeWithTag("site-name").performTextInput("www.example.com")
        assertNull(served)
        rule.onNodeWithTag("site-yes").performClick()
        assertEquals("www.example.com" to 8080, served)
    }

    @Test fun aServedWebsiteCanBeStopped() {
        var stopped = 0
        rule.setContent { HqTheme { Column { SiteRow(SiteInfo("www.example.com", 8080), onServe = { _, _ -> }, onStop = { stopped++ }) } } }
        rule.onNodeWithTag("site-stop").performClick()
        assertEquals(1, stopped)
    }

    @Test fun aPortIsANumberInRange() {
        assertEquals(8080, PairingWords.sitePort(" 8080 "))
        assertNull(PairingWords.sitePort("0"))
        assertNull(PairingWords.sitePort("70000"))
        assertNull(PairingWords.sitePort("http"))
    }
}
