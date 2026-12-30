package example.hq.spike.talk

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.test.core.app.ApplicationProvider
import example.hq.spike.R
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
    private var again = 0
    private val opened = ArrayList<String?>()
    private val asked = ArrayList<Any>()

    private fun show(state: TalkState, setup: TalkSetup = TalkSetup(emptyList()), note: String? = null) =
        rule.setContent { HqTheme { TalkScreen(state, setup, note, TalkActions(onStart = { started++ }, onEnd = { ended++ }, onPlaceAgain = { again++ }, onAct = { sent += it }, onWaiting = { opened += it }, onAway = { asked += it }, onAwayModel = { asked += it }, onVoice = { asked += it })) } }

    @Test fun withoutTheVoiceTheDownloadTakesThePlaceOfStart() {
        val missing = TalkParts(ApplicationProvider.getApplicationContext()).missing()
        assertEquals(TalkParts.IDS, missing.map { it.id }.toSet())
        show(TalkState(), TalkSetup(missing.drop(1)))
        rule.onNodeWithText("Download · 65 MB").performScrollTo().assertIsDisplayed()
        rule.onNodeWithText("Start talking").assertDoesNotExist()
    }

    @Test fun whileTheVoiceUnpacksTheScreenSaysHowFarItIs() {
        val missing = TalkParts(ApplicationProvider.getApplicationContext()).missing()
        show(TalkState(), TalkSetup(missing.drop(1), placing = TalkPlacing.State.On(34)))
        rule.onNodeWithText("Unpacking the voice parts").assertIsDisplayed()
        rule.onNodeWithText("34% done. This happens once and can take a few minutes. It goes on if you leave this screen.").assertIsDisplayed()
        rule.onNodeWithText("Download · 65 MB").assertDoesNotExist()
        rule.onNodeWithText("Start talking").assertDoesNotExist()
    }

    @Test fun aVoiceThatDidNotUnpackCanBeTriedAgainWithoutDownloadingIt() {
        val missing = TalkParts(ApplicationProvider.getApplicationContext()).missing()
        show(TalkState(), TalkSetup(missing.drop(1), placing = TalkPlacing.State.Failed))
        rule.onNodeWithText("Download · 65 MB").assertDoesNotExist()
        rule.onNodeWithText("Try again").performClick()
        assertEquals(1, again)
    }

    @Test fun withEverythingHereATapStarts() {
        show(TalkState(), TalkSetup(emptyList(), usual = TalkUsual.Usual(1_240, 2_300)))
        rule.onNodeWithText("Lately half the answers began within 1.2 s, and nine in ten within 2.3 s.").performScrollTo().assertIsDisplayed()
        rule.onNodeWithText("Start talking").performClick()
        assertEquals(1, started)
    }

    @Test fun theVoiceIsPickedAndAPhoneThatIsTooSlowSaysSo() {
        show(TalkState(), TalkSetup(emptyList(), older = true))
        rule.onNodeWithText("This phone was too slow for these voices, so HQ used the one from before. Pick a voice to have it try again.").performScrollTo().assertIsDisplayed()
        rule.onNodeWithText("Voice 7").performClick()
        assertEquals(listOf<Any>(TalkSpeaker.Seven), asked)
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

    private val plumber = TalkCard("val_2", "A question to answer", "", "Which day suits the plumber?", listOf("a" to "Thursday", "b" to "Friday"), true)
    private val merge = TalkCard("val_1", "Merge pull requests", "Merge two", null, emptyList(), true)

    @Test fun aQuestionIsAnsweredHere() {
        show(TalkState(TalkPhase.On, cards = listOf(plumber, merge), older = 2))
        rule.onNodeWithText("Which day suits the plumber?").assertIsDisplayed()
        rule.onNodeWithText("Friday").performScrollTo().performClick()
        rule.onNodeWithText("Dismiss").performScrollTo().performClick()
        assertEquals(listOf("val_2 b", "val_2 "), sent.map { it.getString("card") + " " + it.optString("option") })
        rule.onNodeWithText("3 more wait in HQ").performScrollTo().performClick()
        assertEquals(listOf<String?>(null), opened)
    }

    @Test fun aRequestIsAllowedOnlyOnItsOwnCard() {
        show(TalkState(TalkPhase.On, cards = listOf(merge)))
        rule.onNodeWithText("Allow", substring = true).assertDoesNotExist()
        rule.onNodeWithText("Decline").performScrollTo().performClick()
        assertEquals("val_1", sent.single().getString("card"))
        rule.onNodeWithText(testWords().s(R.string.approval_banner_review)).performScrollTo().performClick()
        assertEquals(listOf<String?>("val_1"), opened)
    }

    @Test fun whatWaitsNeverTakesTheWordsOrTheButtonsAway() {
        val job = TalkJob("1", "compare the solar quotes and tell me which is the cheapest over ten years", "needs_tap")
        show(TalkState(TalkPhase.On, cloud = "vendor", lines = listOf(TalkSaid(false, "One thing waits.")), jobs = listOf(job), cards = listOf(plumber.copy(question = "Which of these days suits the plumber best? ".repeat(6)), merge), older = 1))
        rule.onNodeWithText("One thing waits.").assertIsDisplayed()
        rule.onNodeWithText("Mute").assertIsDisplayed().performClick()
        rule.onNodeWithText("End").assertIsDisplayed().performClick()
        assertEquals(1, ended)
    }

    private val corner = TalkPlan("Reading corner", "Somewhere quiet to read.", listOf("Two shelves."), listOf("Measure the room.", "Buy the wood."), listOf("Who paints it?"))

    @Test fun aPlanBeginsWithATapAndSaysWhereItGoes() {
        show(TalkState(TalkPhase.On))
        rule.onNodeWithText("Plan together").assertIsDisplayed().performClick()
        assertEquals("plan true", sent.single().let { it.getString("act") + " " + it.getBoolean("on") })
    }

    @Test fun thePlanTakesThePlaceOfTheWordsAndGivesItBack() {
        val lines = List(12) { TalkSaid(it % 2 == 0, "Line number $it, which is long enough to wrap on a small phone.") }
        show(TalkState(TalkPhase.On, cloud = "vendor", lines = lines, planning = true, plan = corner))
        rule.onNodeWithText("Decided 1, steps 2, open 1").assertIsDisplayed()
        rule.onNodeWithText("Two shelves.").assertDoesNotExist()
        rule.onNodeWithText("Show the plan").performClick()
        rule.onNodeWithText("Who paints it?").performScrollTo().assertIsDisplayed()
        rule.onNodeWithText("Mute").assertIsDisplayed()
        rule.onNodeWithText("Back to the words").performClick()
        rule.onNodeWithText("Who paints it?").assertDoesNotExist()
    }

    @Test fun thePlanIsThereAtTheEnd() {
        show(TalkState(TalkPhase.Over, how = "saved", plan = corner))
        rule.onNodeWithText("Buy the wood.").performScrollTo().assertIsDisplayed()
    }

    @Test fun thePlanIsReadAsHqWritesIt() {
        val told = JSONObject("""{"show":"plan","on":true,"plan":{"about":"Reading corner","goal":"Somewhere quiet to read.","decided":["Two shelves."],"steps":["Measure the room.","Buy the wood."],"open":["Who paints it?"]}}""")
        val s = TalkState(TalkPhase.On).take(told)
        assertEquals(true to corner, s.planning to s.plan)
        assertEquals(TalkLine.Do(TalkCommand.Patient(true)), TalkWire.read("""{"do":"patient","on":true}"""))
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

    @Test fun aTalkWithoutAComputerIsOneTapAwayAndSaysWhoGetsTheWords() {
        val away = TalkAway.of(JSONObject("""{"cloud":false,"model":"a","models":[{"id":"a","model":"small-1","who":"vendor"},{"id":"b","model":"large-1","who":"other"}]}"""))
        show(TalkState(TalkPhase.Over, how = "no:busy"), TalkSetup(emptyList(), away = away))
        rule.onNodeWithText("go to vendor", substring = true).performScrollTo().assertIsDisplayed()
        rule.onNodeWithText("large-1").assertDoesNotExist()
        rule.onNodeWithText("Think online").performScrollTo().performClick()
        assertEquals(listOf<Any>(true), asked)
    }

    @Test fun whoAnswersInsteadCanBePicked() {
        val models = listOf(TalkModel("a", "small-1", "vendor"), TalkModel("b", "large-1", "other"))
        show(TalkState(), TalkSetup(emptyList(), away = TalkAway(true, "b", models)))
        rule.onNodeWithText("go to other", substring = true).performScrollTo().assertIsDisplayed()
        rule.onNodeWithText("small-1").performScrollTo().performClick()
        assertEquals(listOf<Any>("a"), asked)
    }

    @Test fun aTalkThatThinksOnlineSaysSoAllTheTime() {
        show(TalkState(TalkPhase.On, cloud = "vendor"))
        rule.onNodeWithText("Thinking online. Your words go to vendor.").assertIsDisplayed()
    }

    @Test fun everyWayATalkEndsHasWords() {
        val w = testWords()
        for (how in listOf("no_lender", "busy", "no_model", "version", "no_hq", "old_hq")) assertNotNull(how, TalkWords.why(w, TalkState(how = TalkSession.NO + how)))
        for (why in TalkTrouble.entries) assertNotNull(why.wire, TalkWords.why(w, TalkState(how = "failed", why = why.wire)))
        for (how in listOf("saved", "nothing", "not_saved")) assertTrue(TalkWords.over(w, TalkState(how = how)).isNotBlank())
    }
}
