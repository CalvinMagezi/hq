package example.hq.spike.ui.settings

import android.app.Application
import android.provider.Settings
import androidx.activity.ComponentActivity
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.core.app.ApplicationProvider
import example.hq.spike.R
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class AccessAskTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @Test fun aRefusalLeadsToThePhonesOwnPageInsteadOfAButtonThatDoesNothing() {
        var refused by mutableStateOf(false)
        var asked = 0
        rule.setContent { HqTheme { AccessAsk(refused, R.string.contacts_need_access, R.string.contacts_denied_note, R.string.contacts_allow) { asked++ } } }
        rule.onNodeWithText("Allow contacts access").performClick()
        assertEquals(1, asked)
        refused = true
        rule.onNodeWithText("Open Android settings").performClick()
        assertEquals(1, asked)
        val opened = shadowOf(ApplicationProvider.getApplicationContext<Application>()).nextStartedActivity ?: shadowOf(rule.activity).nextStartedActivity
        assertEquals(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, opened.action)
    }
}
