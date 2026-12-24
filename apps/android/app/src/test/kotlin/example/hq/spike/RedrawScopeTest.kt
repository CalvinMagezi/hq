package example.hq.spike

import android.content.Intent
import androidx.compose.runtime.Composer
import androidx.compose.runtime.CompositionTracer
import androidx.compose.runtime.InternalComposeTracingApi
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.lifecycle.ViewModelProvider
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import example.hq.spike.ui.chat.ChatUiState
import example.hq.spike.ui.chat.ChatViewModel
import example.hq.spike.ui.chat.LiveReply
import example.hq.spike.ui.chat.Speaker
import example.hq.spike.ui.chat.UiMessage
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/**
 * A letter typed or a word streamed must not draw the messages already on screen again. One object built afresh at the root of the
 * app and handed down through a static composition local did exactly that, on every screen, and nothing showed it but a slow phone.
 */
@OptIn(InternalComposeTracingApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], qualifiers = "w390dp-h844dp-xxhdpi")
class RedrawScopeTest {
    @get:Rule val rule = createEmptyComposeRule()

    /** Names of the composables that ran since the last [drawnBy]. */
    private val ran = ArrayList<String>()

    @After fun stopTracing() = Composer.setTracer(object : CompositionTracer {
        override fun traceEventStart(key: Int, dirty1: Int, dirty2: Int, info: String) {}
        override fun traceEventEnd() {}
        override fun isTraceInProgress() = false
    })

    @Test fun typingAndStreamingLeaveTheMessagesAlone() {
        Composer.setTracer(object : CompositionTracer {
            override fun traceEventStart(key: Int, dirty1: Int, dirty2: Int, info: String) { ran.add(info) }
            override fun traceEventEnd() {}
            override fun isTraceInProgress() = true
        })
        val intent = Intent(ApplicationProvider.getApplicationContext(), ShellActivity::class.java).putExtra("fixture", "empty")
        ActivityScenario.launch<ShellActivity>(intent).use { scenario ->
            lateinit var chat: ChatViewModel
            scenario.onActivity { chat = ViewModelProvider(it)[ChatViewModel::class.java] }
            val messages = (0 until 20).flatMap { listOf(UiMessage("u$it", Speaker.User, "Question $it"), UiMessage("r$it", Speaker.Reply, "**Answer** $it\n\n- one\n- two")) }
            val drawnFirst = drawnBy { chat.freeze(ChatUiState(threadId = "t1", messages = messages)) }
            assertTrue("the chat was not drawn", drawnFirst.messages() > 0)

            val typed = drawnBy { chat.actions.onDraft("h") }
            assertTrue("typing did not reach the box", typed.any { "Composer" in it })
            assertEquals("messages drawn again for a typed letter", 0, typed.messages())

            drawnBy { chat.freeze(chat.state.value.copy(live = LiveReply(text = "Starting"))) }
            val streamed = drawnBy { chat.freeze(chat.state.value.copy(live = LiveReply(text = "Starting to answer"))) }
            assertTrue("the reply being written was not drawn", streamed.any { "LiveReplyBubble" in it })
            assertEquals("messages drawn again for a streamed word", 0, streamed.messages())
        }
    }

    private fun drawnBy(change: () -> Unit): List<String> {
        ran.clear()
        rule.runOnUiThread(change)
        rule.waitForIdle()
        return ran.toList()
    }

    private fun List<String>.messages() = count { ".ui.chat.MessageItem (" in it }
}
