package example.hq.spike.ui.notes

import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.Box
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** The Vault's rows that hold a sentence and two buttons, at the text size a phone can be set to. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "w360dp-h780dp-xhdpi")
class ChangedCardTest {
    @get:Rule val rule = createComposeRule()

    private fun large(content: @androidx.compose.runtime.Composable () -> Unit) = rule.setContent {
        HqTheme { CompositionLocalProvider(LocalDensity provides Density(LocalDensity.current.density, 1.6f)) { Box(Modifier.width(360.dp)) { content() } } }
    }

    @Test fun seeTheirVersionGoesOnceItIsShownAndStaysWhenItCouldNotBeRead() {
        large { ChangedCard(Conflict(null, theirs = "Salt 1,800"), NotesActions()) }
        rule.onNodeWithText("Salt 1,800").assertIsDisplayed()
        rule.onNodeWithText("See their version").assertDoesNotExist()
        rule.onNodeWithText("Keep both").assertIsDisplayed()
    }

    @Test fun anUnreadVersionIsNotCalledEmpty() {
        large { ChangedCard(Conflict(null), NotesActions()) }
        rule.onNodeWithText("Their version is empty.").assertDoesNotExist()
        rule.onNodeWithText("See their version").assertIsDisplayed()
    }

    @Test fun theSetAsideLineHasItsOwnLineAboveItsButtons() {
        large { HealthPage(NotesUi(health = VaultHealth(dead = 14, setAside = 12)), NotesActions()) }
        val line = rule.onNodeWithText("12 older ones are set aside").getUnclippedBoundsInRoot()
        val button = rule.onNodeWithText("Count them again").getUnclippedBoundsInRoot()
        assertTrue("the button starts at ${button.top}, the line ends at ${line.bottom}", button.top >= line.bottom)
        rule.onNodeWithText("Leave the rest alone").assertIsDisplayed()
    }
}
