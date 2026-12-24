package online.agenthq.keys

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import java.io.File
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class KeysSettingsTest {
    @get:Rule val compose = createAndroidComposeRule<KeysSettingsActivity>()

    @Test
    fun oneTapDoesNotEraseWhatWasLearned() {
        val learned = File(compose.activity.noBackupFilesDir, "learned").apply { writeText("w boda boda 2\n") }
        val forget = compose.onNodeWithText(compose.activity.getString(R.string.forget))
        forget.performScrollTo().performClick()
        compose.onNodeWithText(compose.activity.getString(R.string.forget_sure)).assertIsDisplayed()
        assertTrue(learned.exists())
        forget.performClick()
        compose.onNodeWithText(compose.activity.getString(R.string.forgotten)).assertIsDisplayed()
        assertFalse(learned.exists())
    }
}
