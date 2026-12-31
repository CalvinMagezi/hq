package example.hq.spike.voice

import android.content.Intent
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.test.core.app.ActivityScenario
import example.hq.spike.R
import example.hq.spike.download.Downloads
import example.hq.spike.download.DlState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

/** The screen HQ Keys opens when voice typing is not ready. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class VoiceSetupActivityTest {
    @get:Rule val rule = createEmptyComposeRule()
    private val context = RuntimeEnvironment.getApplication()

    @Test fun theKeyboardCanOpenItByItsAction() {
        val asked = Intent("online.agenthq.action.VOICE_SETUP").setPackage(context.packageName)
        assertNotNull(context.packageManager.resolveActivity(asked, 0))
    }

    @Test fun openingItDownloadsNothingByItself() {
        ActivityScenario.launch(VoiceSetupActivity::class.java).use {
            rule.onNodeWithText(context.getString(R.string.voice_setup_title)).assertIsDisplayed()
            rule.waitForIdle()
            val state = Downloads.states.value[VoiceModels.ITEM_ID] ?: DlState.Ready
            assertEquals(DlState.Ready, state)
        }
    }
}
