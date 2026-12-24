package example.hq.spike.ui.chat

import androidx.activity.ComponentActivity
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import example.hq.spike.data.Topic
import example.hq.spike.data.TopicChat
import example.hq.spike.data.TopicRef
import example.hq.spike.data.TopicState
import example.hq.spike.data.TopicsConfig
import example.hq.spike.ui.shell.HqShell
import example.hq.spike.ui.shell.Place
import example.hq.spike.ui.theme.HqTheme
import java.time.Instant
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** The Topics tab as the owner meets it: on the bar, the groups in order, search, and a tap that opens a topic. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "w360dp-h740dp-xhdpi")
class TopicsTabTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    private val now = Instant.now().toString()

    private fun topic(name: String, state: TopicState = TopicState.Open, running: Boolean = false, needs: Boolean = false, line: String? = null) = Topic(
        ref = TopicRef("t-$name", name.lowercase().replace(' ', '-'), name), state = state, keptOpen = false, initiativeId = null,
        createdAt = "2026-01-02T10:00:00+00:00", lastActivityAt = now, settledAt = now.takeIf { state == TopicState.Settled }, messageCount = 4,
        folded = true, needsOwner = needs, running = running, chat = TopicChat("th-$name", running, needs, null), line = line,
    )

    private val topics = TopicsUi(
        config = TopicsConfig(2, true, 60, 7),
        list = TopicList(
            listOf(
                topic("Shop website", line = "Waiting on the printer's quote"),
                topic("Garden plan", running = true),
                topic("Rent papers", needs = true),
                topic("Old trip", state = TopicState.Settled),
            ),
        ),
    )

    private fun count(text: String, n: Int) = rule.onAllNodesWithText(text).assertCountEquals(n)

    @Test fun theTabListsEveryTopicFindsOneAndOpensIt() {
        var opened by mutableStateOf<TopicRef?>(null)
        rule.setContent {
            HqTheme {
                HqShell(startAt = Place.Chat) { place ->
                    if (place == Place.Topics) TopicsScreen(topics, onOpen = { opened = it }, onRefresh = {}, onSettings = {})
                }
            }
        }
        rule.onNodeWithText("Topics").performClick()
        listOf("NEEDS YOU", "HQ IS WORKING ON", "RECENT").forEach { count(it, 1) }
        listOf("Rent papers", "Garden plan", "Shop website", "Waiting on the printer's quote").forEach { count(it, 1) }

        // Settled topics wait behind a tap, but a search finds them at once.
        count("Old trip", 0)
        rule.onNode(hasSetTextAction()).performTextInput("trip")
        count("Old trip", 1)
        count("Shop website", 0)
        rule.onNodeWithText("Old trip").performClick()
        rule.runOnIdle { assertEquals("t-Old trip", opened?.id) }
    }
}
