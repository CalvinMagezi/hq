package example.hq.spike.ui.work

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import androidx.activity.ComponentActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.core.app.ApplicationProvider
import example.hq.spike.data.GoalRow
import example.hq.spike.data.Watched
import example.hq.spike.data.WorkItem
import example.hq.spike.ui.shell.Words
import example.hq.spike.ui.theme.HqTheme
import example.hq.spike.ui.theme.Mts
import java.io.File
import java.time.LocalDateTime
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w390dp-h700dp-xhdpi")
class WorkScreenTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private val w get() = Words.of(ApplicationProvider.getApplicationContext<Context>())

    private val list = WorkItem.list(
        """{"items":[
          {"kind":"job","id":"t1","title":"Find a stylus phone better than the A32","state":"working","since":"2026-11-03T08:00:00Z",
           "now":{"key":"web_search_for","params":{"query":"stylus phone prices"}},"last":null,
           "steps":[{"words":{"key":"notes_search_for","params":{"query":"A32"}},"done":true},{"words":{"key":"no_such_step"},"done":true}]},
          {"kind":"helper","id":"s1","title":null,"agent":"claude-code","host":"local","state":"working","since":"2026-11-03T08:01:00Z"},
          {"kind":"job","id":"t2","title":"Update the edge server","state":"waiting","since":"2026-11-03T07:46:00Z"},
          {"kind":"routine","id":"x"}
        ]}""",
    )
    private val now = LocalDateTime.of(2026, 11, 3, 8, 8)

    private fun show(state: WorkUi, onOpen: (WorkItem) -> Unit = {}, onAnswer: () -> Unit = {}, onTopics: () -> Unit = {}) =
        rule.setContent { HqTheme { Box(Modifier.fillMaxSize().background(Mts.Surface000)) { WorkScreen(state, onOpen, onAnswer, onTopics) } } }

    private fun picture(name: String) {
        val dir = System.getenv("HQ_PICTURES") ?: return
        val view = rule.activity.window.decorView
        val bitmap = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
        rule.runOnUiThread { view.draw(Canvas(bitmap)) }
        File(dir, name).outputStream().use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }

    @Test fun eachRowSaysWhatItIsDoingAndWhoRunsIt() {
        assertEquals(3, list.size)
        assertEquals("Searching the web for “stylus phone prices”…", WorkWords.doing(w, list[0]))
        assertEquals("Your job, 8 min", WorkWords.who(w, list[0], now))
        assertEquals("Claude helper", WorkWords.title(w, list[1]))
        assertEquals("Claude on this phone, 7 min", WorkWords.who(w, list[1], now))
        assertEquals("Waiting for you", WorkWords.doing(w, list[2]))
    }

    @Test fun anOpenJobListsItsStepsAndSaysWhereTheAnswerGoes() {
        rule.setContent { HqTheme { Box(Modifier.fillMaxSize().background(Mts.Surface000)) { JobNow(list[0]) } } }
        rule.onNodeWithText("Searching the web for “stylus phone prices”…").assertIsDisplayed()
        rule.onNodeWithText("Searched your Vault for “A32”").assertIsDisplayed()
        rule.onNodeWithText("The answer comes back to Chat.").assertIsDisplayed()
        picture("phone-job.png")
    }

    @Test fun aWaitingRowLeadsToWhereItIsAnswered() {
        var answered = 0
        val opened = mutableListOf<String>()
        var topics = 0
        show(WorkUi(list, loaded = true), onOpen = { opened += it.id }, onAnswer = { answered++ }, onTopics = { topics++ })
        rule.onNodeWithText("Answer in Inbox").performClick()
        rule.onNodeWithText("Find a stylus phone better than the A32").performClick()
        rule.onNodeWithText("Topics").performClick()
        assertEquals(1, answered)
        assertEquals(listOf("t1"), opened)
        assertEquals(1, topics)
        picture("phone-work.png")
    }

    @Test fun theTopicsRowSaysWhenATopicHasSomethingNew() {
        rule.setContent { HqTheme { WorkScreen(WorkUi(loaded = true), {}, {}, {}, newAnswers = 2) } }
        rule.onNodeWithText("2 new answers").assertIsDisplayed()
    }

    @Test fun aQuietDaySaysSoAndKeepsTheWayToTopics() {
        show(WorkUi(loaded = true))
        rule.onNodeWithText("Nothing is running").assertIsDisplayed()
        rule.onNodeWithText("Topics").assertIsDisplayed()
        picture("phone-quiet.png")
    }

    private val goals = GoalRow.list(
        """{"goals":[
          {"id":"goal-1","title":"Fill the hall","state":"active","now":{"kind":"out_of_starts"},"lines":[{"value":8,"target":20,"passed":false}],"waiting_on_you":[]},
          {"id":"goal-2","title":"Plan the picnic","state":"active","lines":[{"passed":true},{"passed":false}],"waiting_on_you":[{"ask_id":"a1"}]},
          {"id":"goal-3","title":"Old idea","state":"draft","lines":[],"waiting_on_you":[]}
        ]}""",
    )

    @Test fun aGoalThatWaitsOnYouComesFirstAndAnIdeaIsLeftOut() {
        assertEquals(listOf("goal-2", "goal-1"), goals.map { it.id })
        assertEquals(1 to 2, goals[0].done to goals[0].total)
        assertEquals(8 to 20, goals[1].done to goals[1].total)
        assertEquals("out_of_starts", goals[1].now)
    }

    @Test fun eachGoalIsOneTapFromItsPage() {
        val opened = mutableListOf<String?>()
        var answered = 0
        var started = 0
        rule.setContent { HqTheme { Box(Modifier.fillMaxSize().background(Mts.Surface000)) { WorkScreen(WorkUi(loaded = true, goals = goals), {}, { answered++ }, {}, onGoals = { opened += it }, onNewGoal = { started++ }) } } }
        // Active with no helper starts left is not "Running".
        rule.onNodeWithText("Stopped · 8 of 20").assertIsDisplayed()
        rule.onNodeWithText("Nothing is running").assertDoesNotExist()
        rule.onNodeWithText("Fill the hall").performClick()
        rule.onNodeWithText("Answer in Inbox").performClick()
        rule.onNodeWithText("All goals").performClick()
        rule.onNodeWithText("New goal").performClick()
        assertEquals(listOf("goal-1", null), opened)
        assertEquals(1 to 1, answered to started)
        picture("phone-work-goals.png")
    }

    @Test fun withNoGoalsTheWayToSetOneIsStillThere() {
        val opened = mutableListOf<String?>()
        var started = 0
        rule.setContent { HqTheme { Box(Modifier.fillMaxSize().background(Mts.Surface000)) { WorkScreen(WorkUi(loaded = true), {}, {}, {}, onGoals = { opened += it }, onNewGoal = { started++ }) } } }
        rule.onNodeWithText("Goals").performClick()
        rule.onNodeWithText("New goal").performClick()
        assertEquals(listOf<String?>(null), opened)
        assertEquals(1, started)
    }

    @Test fun beforeTheFirstAnswerThePlaceIsNeverBlank() {
        show(WorkUi())
        rule.onNodeWithTag("skeleton", useUnmergedTree = true).assertExists()
        rule.onNodeWithText("Nothing is running").assertDoesNotExist()
        rule.onNodeWithText("Topics").assertIsDisplayed()
    }

    @Test fun aReadThatFailedCanBeTriedAgain() {
        var retried = 0
        rule.setContent { HqTheme { WorkScreen(WorkUi(failed = true), {}, {}, {}, onRetry = { retried++ }) } }
        rule.onNodeWithText("Try again").performClick()
        rule.onNodeWithTag("skeleton", useUnmergedTree = true).assertDoesNotExist()
        assertEquals(1, retried)
    }

    @Test fun whatHqWatchesIsListedAndStoppedOnTheSecondTap() {
        val watched = Watched.list(
            """{"items":[
              {"source":"watch","id":"w1","title":"Zoho inbox","about":"something new appears in Zoho (list emails)","every_minutes":10,"last":null,"until":"27 Jan"},
              {"source":"routine","id":"r1","title":"Morning post","about":"every day at 07:00"},
              {"source":"unknown","id":"x"}
            ]}""",
        )
        assertEquals(2, watched.size)
        val stopped = mutableListOf<String>()
        rule.setContent { HqTheme { Box(Modifier.fillMaxSize().background(Mts.Surface000)) { WorkScreen(WorkUi(loaded = true, watched = watched), {}, {}, {}, onStop = { stopped += it.id }) } } }
        rule.onNodeWithText("Watching").assertIsDisplayed()
        rule.onNodeWithText("Waiting until something new appears in Zoho (list emails)").assertIsDisplayed()
        rule.onNodeWithText("Looks every 10 min · Ends 27 Jan").assertIsDisplayed()
        rule.onNodeWithText("Pause").assertIsDisplayed()
        picture("phone-watching.png")
        rule.onNodeWithText("Stop").performClick()
        assertEquals(emptyList<String>(), stopped)
        rule.onNodeWithText("Tap again to stop").performClick()
        assertEquals(listOf("w1"), stopped)
    }

    @Test fun aFailedReadNeverSaysNothingIsRunning() {
        show(WorkUi(loaded = true, failed = true))
        rule.onNodeWithText("HQ could not be asked what is running", substring = true).assertIsDisplayed()
        rule.onNodeWithText("Nothing is running").assertDoesNotExist()
        rule.onNodeWithText("Topics").assertIsDisplayed()
    }
}
