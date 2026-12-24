package example.hq.spike.ui.pairing

import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Column
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class ForgetEdgeTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test fun losingThePublicNameAsksFirst() {
        var forgotten = 0
        rule.setContent { HqTheme { Column { ForgetEdge { forgotten++ } } } }
        rule.onNodeWithTag("edge-forget").performClick()
        assertEquals(0, forgotten)
        rule.onNodeWithText(PairingWords.EDGE_FORGET_KEEP).performClick()
        rule.onNodeWithText(PairingWords.EDGE_FORGET_TITLE).assertDoesNotExist()
        rule.onNodeWithTag("edge-forget").performClick()
        rule.onNodeWithTag("edge-forget-yes").performClick()
        assertEquals(1, forgotten)
    }
}
