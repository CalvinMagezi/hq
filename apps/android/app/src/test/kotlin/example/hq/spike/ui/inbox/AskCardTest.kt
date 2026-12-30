package example.hq.spike.ui.inbox

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import example.hq.spike.data.AskFacts
import example.hq.spike.data.AskOption
import example.hq.spike.data.AskQuestion
import example.hq.spike.data.AskSignIn
import example.hq.spike.ui.theme.HqTheme
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w390dp-h1200dp-xxhdpi")
class AskCardTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private val ask = AskFacts(
        askId = "ask-1", title = "Next for the launcher", context = "Helpers finished 019 and 022.", urgency = "today", risk = "R0", confidence = null,
        status = "pending", snoozedUntil = null, quick = null,
        questions = listOf(
            AskQuestion(
                "next", "Next step", "What should HQ do next?", false,
                listOf(AskOption("a", "Start 023 and 024", recommended = true, consequence = "Starts 2 helpers now"), AskOption("b", "Review 019 first", consequence = "HQ waits")),
            ),
        ),
    )

    private fun card() = InboxCard("n1", CardKind.Ask, ask.title, ask.context.orEmpty(), "HQ", "2026-12-19T10:00:00Z", CardIcon.Sparkle, null, false, "", null, "HQ", "pending", ask = ask)

    private fun show(actions: InboxActions, sending: Boolean = false) {
        rule.setContent { HqTheme { AskAnswerRow(card(), sending, offline = false, actions = actions) } }
    }

    @Test fun showsTheRecommendedPickWithItsConsequenceAndOther() {
        show(InboxActions())
        rule.onNodeWithText("Start 023 and 024").assertIsDisplayed()
        rule.onNodeWithText("Starts 2 helpers now").assertIsDisplayed()
        rule.onNodeWithText("HQ waits").assertIsDisplayed()
        rule.onNodeWithText("Low risk").assertIsDisplayed()
        rule.onNodeWithTag("ask-other-next").assertIsDisplayed()
        // HQ's pick starts chosen, so Send is on.
        rule.onNodeWithTag("ask-send").assertIsEnabled()
    }

    @Test fun sendGivesHqsPickAndTheWordsOfTheChoice() {
        var got: JSONObject? = null
        var words = ""
        show(InboxActions(onAskAnswer = { _, answers, w -> got = answers; words = w }))
        rule.onNodeWithTag("ask-send").performClick()
        assertEquals("a", got!!.getJSONObject("next").getJSONArray("options").getString(0))
        assertEquals("Start 023 and 024", words)
    }

    @Test fun tappingAnotherOptionChangesTheAnswer() {
        var got: JSONObject? = null
        show(InboxActions(onAskAnswer = { _, answers, _ -> got = answers }))
        rule.onNodeWithTag("ask-option-b").performClick()
        rule.onNodeWithTag("ask-send").performClick()
        assertEquals("b", got!!.getJSONObject("next").getJSONArray("options").getString(0))
    }

    @Test fun otherNeedsWordsBeforeSendAndSendsThemVerbatim() {
        var got: JSONObject? = null
        show(InboxActions(onAskAnswer = { _, answers, _ -> got = answers }))
        rule.onNodeWithTag("ask-other-next").performClick()
        rule.onNodeWithTag("ask-send").assertIsNotEnabled()
        rule.onNodeWithTag("ask-other-text-next").performTextInput("Wait for Monday")
        rule.onNodeWithTag("ask-send").assertIsEnabled().performClick()
        assertEquals("Wait for Monday", got!!.getJSONObject("next").getString("other"))
    }

    @Test fun notNowAndNotAnsweringAreTheirOwnAnswers() {
        var notNow = 0
        var cleared = 0
        show(InboxActions(onAskNotNow = { notNow++ }, onClear = { cleared++ }))
        rule.onNodeWithTag("ask-not-now").performClick()
        rule.onNodeWithText("Skip this question").performClick()
        assertEquals(1, notNow)
        assertEquals(1, cleared)
    }

    @Test fun anAskNeverOffersAllow() {
        show(InboxActions())
        rule.onNodeWithText("Allow once").assertDoesNotExist()
    }

    @Test fun aSignInIsAnsweredWithOneTapAndAsksNothingElse() {
        var got: JSONObject? = null
        var words = ""
        val signIn = ask.copy(
            risk = "R1", signIn = AskSignIn("Microsoft", "47"),
            questions = listOf(
                AskQuestion("sign_in", "Sign-in", "Enter the number in your authenticator app. HQ carries on by itself.", false, listOf(AskOption("again", "Send a new one"), AskOption("stop", "Stop"))),
            ),
        )
        rule.setContent { HqTheme { AskAnswerRow(card().copy(ask = signIn), false, offline = false, actions = InboxActions(onAskAnswer = { _, answers, w -> got = answers; words = w })) } }
        rule.onNodeWithText("47").assertIsDisplayed()
        rule.onNodeWithText("Stop").assertIsEnabled()
        for (tag in listOf("ask-send", "ask-not-now", "ask-other-sign_in")) rule.onNodeWithTag(tag).assertDoesNotExist()
        rule.onNodeWithText("Medium risk").assertDoesNotExist()
        rule.onNodeWithText("Send a new one").performClick()
        assertEquals("again", got!!.getJSONObject("sign_in").getJSONArray("options").getString(0))
        assertEquals("Send a new one", words)
    }
}
