package example.hq.spike.ui.inbox

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import example.hq.spike.data.inboxItem
import example.hq.spike.ui.theme.HqTheme
import org.json.JSONArray
import org.json.JSONObject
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
@Config(sdk = [35], qualifiers = "w390dp-h1400dp-xxhdpi")
class RequestBoxTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private fun card(body: String): InboxCard {
        val mail = JSONObject().put("kind", "send").put("to", JSONArray().put("sam@example.com")).put("cc", JSONArray().put("ada@example.com"))
            .put("bcc", JSONArray().put("bo@example.com")).put("subject", "Progress").put("body", body).put("attachments", JSONArray().put("summary.pdf"))
            .put("also", JSONArray())
        val request = JSONObject().put("does", "send an email in Zoho").put("who", "Claude").put("mail", mail)
        val item = JSONObject().put("id", "val_1").put("title", "Claude wants to send an email in Zoho").put("description", "the exact words")
            .put("state", "pending").put("created_at", "2026-01-10T10:00:00Z").put("actions", JSONArray().put("approve").put("reject"))
            .put("metadata", JSONObject().put("request", request))
            .put("waiting", JSONObject().put("kind", "connector").put("quick", true).put("buttons", JSONArray()))
        return InboxWords.card(inboxItem(item))
    }

    private val long = "A line of the report.\n".repeat(60) + "The last line."

    @Test fun aClosedCardAllowsOnlyWhatItShowsWhole() {
        assertTrue(card("Hello Sam").canAllow)
        assertFalse(card(long).canAllow)
        assertEquals("Claude", card("Hello Sam").asked)
    }

    @Test fun theCardShowsEveryRecipientAndTheMessage() {
        val card = card("Hello Sam")
        rule.setContent { HqTheme { NeedCard(card, null, offline = false, actions = InboxActions(), onTakeLook = {}) } }
        for (text in listOf("sam@example.com", "ada@example.com", "bo@example.com", "Progress", "summary.pdf", "Hello Sam")) {
            rule.onNodeWithText(text).assertIsDisplayed()
        }
    }

    @Test fun theDetailsPageShowsEveryWordAndTakesANoWithItsReason() {
        var said: String? = null
        val card = card(long)
        rule.setContent { HqTheme { InboxDetails(card, null, offline = false, actions = InboxActions(onDeclineWith = { _, note -> said = note })) } }
        assertEquals(1, rule.onAllNodesWithText("The last line.", substring = true).fetchSemanticsNodes().size)
        rule.onNodeWithText("Decline and say why").performClick()
        rule.onNodeWithText("Send my no").assertIsNotEnabled()
        rule.onNodeWithTag("decline-note").performTextInput(" Not today ")
        rule.onNodeWithText("Send my no").performClick()
        assertEquals("Not today", said)
    }
}
