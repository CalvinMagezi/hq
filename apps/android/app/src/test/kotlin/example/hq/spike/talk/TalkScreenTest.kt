package example.hq.spike.talk

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.test.core.app.ApplicationProvider
import example.hq.spike.testing.testWords
import example.hq.spike.ui.theme.HqTheme
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w360dp-h740dp-night-xhdpi")
class TalkScreenTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private val sent = ArrayList<JSONObject>()
    private var started = 0
    private var ended = 0

    private fun show(state: TalkState, setup: TalkSetup = TalkSetup(emptyList()), note: String? = null) =
        rule.setContent { HqTheme { TalkScreen(state, setup, note, TalkActions(onStart = { started++ }, onEnd = { ended++ }, onAct = { sent += it })) } }

    @Test fun withoutTheVoiceTheDownloadTakesThePlaceOfStart() {
        val missing = TalkParts(ApplicationProvider.getApplicationContext()).missing()
        assertEquals(TalkParts.IDS, missing.map { it.id }.toSet())
        show(TalkState(), TalkSetup(missing.drop(1)))
        rule.onNodeWithText("Download · 129 MB").performScrollTo().assertIsDisplayed()
        rule.onNodeWithText("Start talking").assertDoesNotExist()
    }

    @Test fun withEverythingHereATapStarts() {
        show(TalkState(), TalkSetup(emptyList(), usual = TalkUsual.Usual(1_240, 2_300)))
        rule.onNodeWithText("Lately half the answers began within 1.2 s, and nine in ten within 2.3 s.").performScrollTo().assertIsDisplayed()
        rule.onNodeWithText("Start talking").performClick()
        assertEquals(1, started)
    }

    @Test fun duringATalkEveryButtonSaysWhatItDoes() {
        show(TalkState(TalkPhase.On, lines = List(12) { TalkSaid(it % 2 == 0, "Line number $it, which is long enough to wrap on a small phone.") }, jobs = listOf(TalkJob("1", "compare the solar quotes", "needs_tap"))))
        rule.onNodeWithText("Listening").assertIsDisplayed()
        rule.onNodeWithText("Waiting for your tap").assertIsDisplayed()
        rule.onNodeWithText("Mute").performClick()
        rule.onNodeWithText("Off the record").performClick()
        rule.onNodeWithText("End").assertIsDisplayed().performClick()
        assertEquals(listOf("mute", "off_record"), sent.map { it.getString("act") })
        assertEquals(1, ended)
    }

    @Test fun whileHqSpeaksItCanBeStopped() {
        show(TalkState(TalkPhase.On, mood = TalkMood.Speaking, saying = "It closes at six"))
        rule.onNodeWithText("Stop speaking").performClick()
        assertEquals("quiet", sent.single().getString("act"))
    }

    @Test fun aTalkThatNeverBeganSaysWhatToDo() {
        show(TalkState(TalkPhase.Over, how = "no:no_lender"))
        rule.onNodeWithText("Think with this Mac", substring = true).assertIsDisplayed()
        rule.onNodeWithText("Try again").assertIsDisplayed()
        rule.onNodeWithText("Nothing was saved").assertDoesNotExist()
    }

    @Test fun everyWayATalkEndsHasWords() {
        val w = testWords()
        for (how in listOf("no_lender", "busy", "no_model", "version", "no_hq", "old_hq")) assertNotNull(how, TalkWords.why(w, TalkState(how = TalkSession.NO + how)))
        for (why in TalkTrouble.entries) assertNotNull(why.wire, TalkWords.why(w, TalkState(how = "failed", why = why.wire)))
        for (how in listOf("saved", "nothing", "not_saved")) assertTrue(TalkWords.over(w, TalkState(how = how)).isNotBlank())
    }
}
