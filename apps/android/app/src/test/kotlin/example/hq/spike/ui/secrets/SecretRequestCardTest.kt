package example.hq.spike.ui.secrets

import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import example.hq.spike.data.PendingSecret
import example.hq.spike.data.SECRET_DELIVERED
import example.hq.spike.data.SecretResolution
import example.hq.spike.data.SecretVar
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w390dp-h1600dp-xxhdpi")
class SecretRequestCardTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @org.junit.Before fun english() = java.util.Locale.setDefault(java.util.Locale.ENGLISH)

    private val request = PendingSecret("sr-1", "t-1", "studio", "repo_env", "/work/app", ".env.local", listOf(SecretVar("API_KEY", "Stripe", false), SecretVar("HOOK", null, true)), "Deploy needs it", "")
    private val delivered = SecretResolution(SECRET_DELIVERED, "sr-1", listOf("API_KEY"), "studio:app/.env.local")
    private val secure get() = rule.activity.window.attributes.flags and WindowManager.LayoutParams.FLAG_SECURE != 0

    /** What the field draws, after its visual transformation: dots while masked, the text itself once revealed. */
    private fun drawn(tag: String): String {
        val out = mutableListOf<TextLayoutResult>()
        rule.onNodeWithTag(tag).fetchSemanticsNode().config[SemanticsActions.GetTextLayoutResult].action?.invoke(out)
        return out.single().layoutInput.text.text
    }

    private fun show(fulfill: suspend (String, Map<String, String>) -> SecretResolution = { _, _ -> delivered }, resolved: (SecretResolution) -> Unit = {}) {
        rule.setContent { HqTheme { SecretRequestCard(request, fulfill, { delivered }, resolved) } }
    }

    @Test fun showsTheTargetTheReasonAndOneMaskedLinePerVariable() {
        show()
        rule.onNodeWithTag("secret-deliver").assertIsNotEnabled()
        rule.onNodeWithText("Target: studio -> /work/app/.env.local").assertIsDisplayed()
        rule.onNodeWithText("Deploy needs it").assertIsDisplayed()
        rule.onNodeWithTag("secret-input-API_KEY").performTextInput("sk-test")
        rule.onNodeWithTag("secret-input-HOOK").performTextInput("hook")
        assertEquals("\u2022".repeat(7), drawn("secret-input-API_KEY"))
        assertEquals("\u2022".repeat(4), drawn("secret-input-HOOK"))
    }

    @Test fun aLockboxCardShowsOnlyTheLineThatSaysWhereTheKeyMayGo() {
        val line = "Lockbox: notes, sent only to api.example.com"
        val asked = request.copy(host = "", targetKind = SecretWords.LOCKBOX, cwd = "", envFile = line)
        rule.setContent { HqTheme { SecretRequestCard(asked, { _, _ -> delivered }, { delivered }, {}) } }
        rule.onNodeWithTag("secret-target").assert(hasText(line))
    }

    @Test fun theEyeRevealsOneLineAndHidesItAgain() {
        show()
        rule.onNodeWithTag("secret-input-API_KEY").performTextInput("sk-test")
        rule.onNodeWithContentDescription("Show API_KEY").performClick()
        assertEquals("sk-test", drawn("secret-input-API_KEY"))
        rule.onNodeWithTag("secret-input-HOOK").performTextInput("hook")
        assertEquals("\u2022".repeat(4), drawn("secret-input-HOOK"))
        rule.onNodeWithContentDescription("Hide API_KEY").performClick()
        assertEquals("\u2022".repeat(7), drawn("secret-input-API_KEY"))
    }

    @Test fun saveAndDeliverPostsTheTypedValueAndClearsTheLine() {
        var sent: Pair<String, Map<String, String>>? = null
        var back: SecretResolution? = null
        show(fulfill = { id, values -> sent = id to values; delivered }, resolved = { back = it })
        rule.onNodeWithTag("secret-input-API_KEY").performTextInput("sk-test")
        rule.onNodeWithTag("secret-deliver").performClick()
        rule.waitForIdle()
        assertEquals("sr-1" to mapOf("API_KEY" to "sk-test"), sent)
        assertEquals(delivered, back)
        rule.onNodeWithTag("secret-input-API_KEY").assert(SemanticsMatcher("empty") { it.config.contains(SemanticsProperties.EditableText) && it.config[SemanticsProperties.EditableText].text == "" })
    }

    @Test fun theReceiptNamesVariablesAndTargetOnly() {
        rule.setContent { HqTheme { SecretReceiptCard(delivered) } }
        rule.onNode(hasText("Delivered API_KEY -> studio:app/.env.local (not saved in chat)")).assertIsDisplayed()
    }

    @Test fun theWindowIsSecureOnlyOnceSomethingIsBeingTypedAndRestoredWhenTheCardGoes() {
        var open by mutableStateOf(true)
        rule.setContent { HqTheme { if (open) SecretRequestCard(request, { _, _ -> delivered }, { delivered }, {}) } }
        // A card waiting with nothing typed leaves screenshots alone.
        assertFalse(secure)
        assertFalse(SecretEntryWindow.held(rule.activity.window))
        rule.onNodeWithTag("secret-input-API_KEY").performTextInput("sk-test")
        rule.waitForIdle()
        assertTrue(secure)
        assertTrue(SecretEntryWindow.held(rule.activity.window))
        rule.runOnIdle { open = false }
        rule.waitForIdle()
        assertFalse(secure)
        assertFalse(SecretEntryWindow.held(rule.activity.window))
    }

    @Test fun submittingSwapsTheCardForItsReceiptAndRestoresTheWindow() {
        var receipt by mutableStateOf<SecretResolution?>(null)
        rule.setContent { HqTheme { receipt?.let { SecretReceiptCard(it) } ?: SecretRequestCard(request, { _, _ -> delivered }, { delivered }, { receipt = it }) } }
        assertFalse(secure)
        rule.onNodeWithTag("secret-input-API_KEY").performTextInput("sk-test")
        rule.waitForIdle()
        assertTrue(secure)
        rule.onNodeWithTag("secret-deliver").performClick()
        rule.waitForIdle()
        rule.onNodeWithTag("secret-receipt").assertIsDisplayed()
        assertFalse(secure)
    }

    @Test fun twoCardsHoldTheFlagTogetherAndAFlagSomeoneElseSetSurvives() {
        val window = rule.activity.window
        rule.runOnUiThread { window.addFlags(WindowManager.LayoutParams.FLAG_SECURE) }
        rule.runOnUiThread { SecretEntryWindow.hold(window); SecretEntryWindow.hold(window) }
        rule.runOnUiThread { SecretEntryWindow.release(window) }
        assertTrue(SecretEntryWindow.held(window))
        rule.runOnUiThread { SecretEntryWindow.release(window) }
        assertFalse(SecretEntryWindow.held(window))
        assertTrue("the pairing screen's own flag must survive", secure)
    }
}
