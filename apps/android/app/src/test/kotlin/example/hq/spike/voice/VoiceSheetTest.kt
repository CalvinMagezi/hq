package example.hq.spike.voice

import androidx.activity.ComponentActivity
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextReplacement
import example.hq.spike.download.DlState
import example.hq.spike.download.Item
import example.hq.spike.measure.DataPurpose
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w390dp-h900dp-xxhdpi")
class VoiceSheetTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private val item = Item("speech", "Speech model", "https://example.com/m.tar.bz2", 57_000_000L, "0".repeat(64), DataPurpose.SpeechModel, 120_000_000L, "m.tar.bz2", speech = true)

    private fun show(phase: VoicePhase, dl: DlState = DlState.Ready, onMic: () -> Unit = {}, onClose: () -> Unit = {}) {
        rule.setContent { HqTheme { VoiceSheet(VoiceState(phase), dl, item, {}, { null }, onMic, onClose) } }
    }

    private val long = "Look at the backup first and tell me what failed last night, then check the release. ".repeat(12)

    @Test fun aLongDictationLeavesDoneOnTheSheet() {
        rule.setContent { HqTheme { VoiceSheet(VoiceState(VoicePhase.Listening, draft = long), DlState.Ready, item, {}, { null }, {}, {}) } }
        rule.onNodeWithText("Listening").assertIsDisplayed()
        rule.onNodeWithText("Done").assertIsDisplayed()
    }

    @Test fun aLongQuestionLeavesItsAnswerAndStopOnTheSheet() {
        rule.setContent { HqTheme { VoiceSheet(VoiceState(VoicePhase.Answering, heard = long, reply = "One moment", threadId = "t1"), DlState.Ready, item, {}, { null }, {}, {}) } }
        rule.onNodeWithText("One moment").assertIsDisplayed()
        rule.onNodeWithText("Stop").assertIsDisplayed()
    }

    @Test fun theMicrophoneButtonSaysAllowAndIsReadOutInFull() {
        show(VoicePhase.MicNeeded)
        rule.onNodeWithText("Allow").assertIsDisplayed()
        rule.onNode(androidx.compose.ui.test.SemanticsMatcher("says Allow microphone") { it.config.getOrNull(androidx.compose.ui.semantics.SemanticsActions.OnClick)?.label == "Allow microphone" }).assertIsDisplayed()
    }

    @Test fun withoutAModelTheDownloadRowAndNotNowTakeThePlaceOfTheMic() {
        var closed = 0
        show(VoicePhase.NeedsModel, onClose = { closed++ })
        rule.onNodeWithText("Hold Home to talk to HQ").assertIsDisplayed()
        rule.onAllNodesWithText("Ask").assertCountEquals(0)
        rule.onNodeWithText("Not now").performClick()
        assertEquals(1, closed)
    }

    @Test fun whileItDownloadsThereIsNoNotNowAndNoMic() {
        show(VoicePhase.Downloading, DlState.Downloading(1_000_000L, onPaid = false))
        rule.onNodeWithText("Getting the speech model").assertIsDisplayed()
        rule.onAllNodesWithText("Ask").assertCountEquals(0)
    }

    @Test fun onceReadyItOffersAskAndNeverStartsListeningByItself() {
        var taps = 0
        show(VoicePhase.ModelReady, onMic = { taps++ })
        rule.onNodeWithText("The speech model is ready").assertIsDisplayed()
        assertEquals(0, taps)
        rule.onNodeWithText("Ask").performClick()
        assertEquals(1, taps)
    }

    @Test fun aFirstRefusalShowsAllowAndTypeInstead() {
        var typed = 0
        rule.setContent { HqTheme { VoiceSheet(VoiceState(VoicePhase.MicNeeded), DlState.Ready, item, {}, { null }, {}, {}, onType = { typed++ }) } }
        rule.onNodeWithText("Microphone needed").assertIsDisplayed()
        rule.onNodeWithText("Type instead").performClick()
        assertEquals(1, typed)
    }

    @Test fun aBlockedMicrophoneOpensAndroidSettings() {
        var opened = 0
        rule.setContent { HqTheme { VoiceSheet(VoiceState(VoicePhase.MicBlocked), DlState.Ready, item, {}, { null }, {}, {}, onSettings = { opened++ }) } }
        rule.onNodeWithText("Microphone off").assertIsDisplayed()
        rule.onNodeWithText("Ask again").assertIsDisplayed()
        rule.onNodeWithText("Open Android settings").performClick()
        assertEquals(1, opened)
    }

    @Test fun openInChatShowsOnceTheThreadIsKnown() {
        var id: String? = null
        rule.setContent { HqTheme { VoiceSheet(VoiceState(VoicePhase.Answering, reply = "Hi", threadId = "t1"), DlState.Ready, item, {}, { null }, {}, {}, onOpenChat = { id = it }) } }
        rule.onNodeWithText("Open in chat").performClick()
        assertEquals("t1", id)
    }

    @Test fun theChipNamesWhatTheQuestionWillMentionAndItsXLeavesItOut() {
        var dropped = 0
        rule.setContent { HqTheme { VoiceSheet(VoiceState(VoicePhase.Idle, screen = "youtube.com"), DlState.Ready, item, {}, { null }, {}, {}, onDropScreen = { dropped++ }) } }
        rule.onNodeWithText("youtube.com").assertIsDisplayed()
        rule.onNodeWithContentDescription("Leave the page out of this question").performClick()
        assertEquals(1, dropped)
    }

    @Test fun theScreenTextIsOfferedByAppAndOnlyGoesAfterATap() {
        var shared = 0
        rule.setContent { HqTheme { VoiceSheet(VoiceState(VoicePhase.Idle, textOffer = TextOffer("Chrome", 900)), DlState.Ready, item, {}, { null }, {}, {}, onShareText = { shared++ }) } }
        assertEquals(0, shared)
        rule.onNodeWithText("Share the text from Chrome").performClick()
        assertEquals(1, shared)
    }

    @Test fun onceSharedTheChipSaysSoAndItsXKeepsTheTextOnThePhone() {
        var dropped = 0
        rule.setContent { HqTheme { VoiceSheet(VoiceState(VoicePhase.Checking, textOffer = TextOffer("Chrome", 900), textShared = true), DlState.Ready, item, {}, { null }, {}, {}, onDropText = { dropped++ }) } }
        rule.onNodeWithText("The text from Chrome goes with this question").assertIsDisplayed()
        rule.onNodeWithContentDescription("Leave the screen text out").performClick()
        assertEquals(1, dropped)
    }

    @Test fun aMoneyScreenSaysWhyItsTextIsNotShared() {
        rule.setContent { HqTheme { VoiceSheet(VoiceState(VoicePhase.Idle, moneyTextLeftOut = true), DlState.Ready, item, {}, { null }, {}, {}) } }
        rule.onNodeWithText("This screen looks like a money message, so it is not shared.").assertIsDisplayed()
        rule.onAllNodesWithText("Share the text from Chrome").assertCountEquals(0)
    }

    @Test fun noOfferIsShownWhileHqIsAnswering() {
        rule.setContent { HqTheme { VoiceSheet(VoiceState(VoicePhase.Answering, textOffer = TextOffer("Chrome", 900)), DlState.Ready, item, {}, { null }, {}, {}) } }
        rule.onAllNodesWithText("Share the text from Chrome").assertCountEquals(0)
    }

    @Test fun withNoChipThereIsNoXAndWithTheHintThereIsAWayToTheSwitch() {
        var opened = 0
        rule.setContent { HqTheme { VoiceSheet(VoiceState(VoicePhase.Idle, screenHint = true), DlState.Ready, item, {}, { null }, {}, {}, onScreenHint = { opened++ }) } }
        rule.onAllNodesWithContentDescription("Leave the page out of this question").assertCountEquals(0)
        rule.onNodeWithText("Open Android settings").performClick()
        assertEquals(1, opened)
    }

    @Test fun theHeardWordsWaitInAFieldAndSendGoesOutAsTheyAre() {
        var sent = ""
        rule.setContent { HqTheme { VoiceSheet(VoiceState(VoicePhase.Checking, draft = "Ask about Bit tensor"), DlState.Ready, item, {}, { null }, {}, {}, onSend = { sent = it }) } }
        rule.onNodeWithText("Check your words").assertIsDisplayed()
        rule.onNodeWithText("Say more").assertIsDisplayed()
        rule.onNodeWithText("Start over").assertIsDisplayed()
        rule.onNodeWithText("Send").performClick()
        assertEquals("Ask about Bit tensor", sent)
    }

    @Test fun aMisheardNameCanBeFixedBeforeItGoes() {
        var sent = ""
        rule.setContent { HqTheme { VoiceSheet(VoiceState(VoicePhase.Checking, draft = "Ask about Bit tensor"), DlState.Ready, item, {}, { null }, {}, {}, onSend = { sent = it }) } }
        rule.onNodeWithText("Ask about Bit tensor").performTextReplacement("Ask about Bittensor")
        rule.onNodeWithText("Send").performClick()
        assertEquals("Ask about Bittensor", sent)
    }

    @Test fun anIdleSheetOffersATypedQuestionAndSendIsOffUntilThereIsText() {
        show(VoicePhase.Idle)
        rule.onNodeWithText("Or type your question").assertIsDisplayed()
        rule.onNodeWithText("Send").assertIsNotEnabled()
    }

    @Test fun theMicAddsToTheWordsAndStartOverThrowsThemAway() {
        var mic = 0
        var over = 0
        rule.setContent { HqTheme { VoiceSheet(VoiceState(VoicePhase.Checking, draft = "I wanted us to see whether you are able to"), DlState.Ready, item, {}, { null }, { mic++ }, {}, onStartOver = { over++ }) } }
        rule.onNodeWithText("Say more").performClick()
        assertEquals(1, mic)
        assertEquals(0, over)
        rule.onNodeWithText("Start over").performClick()
        assertEquals(1, over)
    }

    @Test fun undoShowsOnlyWhileThereIsADictatedPieceToTakeBack() {
        var undone = 0
        rule.setContent { HqTheme { VoiceSheet(VoiceState(VoicePhase.Checking, draft = "a b", canUndo = true), DlState.Ready, item, {}, { null }, {}, {}, onUndo = { undone++ }) } }
        rule.onNodeWithText("Undo").performClick()
        assertEquals(1, undone)
    }

    @Test fun withNothingToTakeBackThereIsNoUndo() {
        rule.setContent { HqTheme { VoiceSheet(VoiceState(VoicePhase.Checking, draft = "a b"), DlState.Ready, item, {}, { null }, {}, {}) } }
        rule.onAllNodesWithText("Undo").assertCountEquals(0)
    }

    @Test fun anEmptyBoxHasNoStartOverAndTheMicSaysAsk() {
        show(VoicePhase.Idle)
        rule.onAllNodesWithText("Start over").assertCountEquals(0)
        rule.onNodeWithText("Ask").assertIsDisplayed()
    }

    @Test fun whileListeningTheWordsShowInTheBoxAndTouchingThemEndsListening() {
        var mic = 0
        rule.setContent { HqTheme { VoiceSheet(VoiceState(VoicePhase.Listening, draft = "I wanted us to see"), DlState.Ready, item, {}, { null }, { mic++ }, {}) } }
        rule.onNodeWithText("Listening").assertIsDisplayed()
        rule.onNodeWithText("Send").assertIsNotEnabled()
        rule.onNodeWithText("I wanted us to see").performClick()
        assertEquals(1, mic)
    }

    @Test fun editsAreReportedWithTheCursorSoDictationKnowsWhereToGo() {
        var seen = ""
        rule.setContent { HqTheme { VoiceSheet(VoiceState(VoicePhase.Checking, draft = "Ask about Bit tensor"), DlState.Ready, item, {}, { null }, {}, {}, onEdit = { text, _, _ -> seen = text }) } }
        rule.onNodeWithText("Ask about Bit tensor").performTextReplacement("Ask about Bittensor")
        assertEquals("Ask about Bittensor", seen)
    }

    @Test fun wordsThatCameBackAreSaidSoAndWaitInTheBox() {
        rule.setContent { HqTheme { VoiceSheet(VoiceState(VoicePhase.Checking, draft = "half a thought", restored = true), DlState.Ready, item, {}, { null }, {}, {}) } }
        rule.onNodeWithText("Your unsent words are back.").assertIsDisplayed()
        rule.onNodeWithText("half a thought").assertIsDisplayed()
    }
}
