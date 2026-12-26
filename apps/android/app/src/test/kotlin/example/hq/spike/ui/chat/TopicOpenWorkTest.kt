package example.hq.spike.ui.chat

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import example.hq.spike.data.LinkedTask
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "w360dp-h740dp-xhdpi")
class TopicOpenWorkTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private fun task(n: Int, status: String, yours: Boolean = false, waitingOn: String? = null) = LinkedTask("id$n", "SITE-$n", "Task $n", status, yours, waitingOn)

    @Test fun onlyWhatIsLeftShowsAndATapAsksByIdNotByTitle() {
        val sent = mutableListOf<String>()
        val tasks = listOf(task(1, "ready_for_review", yours = true), task(2, "blocked", waitingOn = "a host"), task(3, "complete"), task(4, "blocked"), task(5, "ready_for_review"))
        rule.setContent { HqTheme { OpenWorkBox(tasks) { sent += it } } }
        listOf("Task 1", "Waiting on you", "Stuck, waiting for a host", "Task 4", "1 more task").forEach { rule.onNodeWithText(it).assertExists() }
        rule.onAllNodesWithText("Task 3").assertCountEquals(0)
        rule.onNodeWithText("Task 1").performClick()
        rule.onNodeWithText("Task 2").performClick()
        rule.runOnIdle { assertEquals(listOf("Show me what is ready on SITE-1", "What is blocking SITE-2?"), sent) }
    }
}
