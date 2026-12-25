package example.hq.spike.ui.chat

import example.hq.spike.R
import example.hq.spike.data.ChatEvent
import example.hq.spike.data.StepWords
import example.hq.spike.data.StoredMessage
import example.hq.spike.data.ToolStep
import java.time.Instant
import java.time.ZoneOffset
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ChatReducerTest {
    private val saved = StoredMessage("m1", "t1", "user", "hello", "x", emptyList(), false)

    @Test
    fun myQuestionIsSwappedForTheSavedOneAndTheChatLearnsItsId() {
        val s = ChatUiState(messages = listOf(UiMessage("c1", Speaker.User, "hello", sending = true)))
        val out = ChatReducer.apply(s, ChatEvent.TurnStart("t1", "c1", saved), setOf("c1"))
        assertEquals("t1", out.threadId)
        assertEquals(listOf(UiMessage("m1", Speaker.User, "hello", createdAt = "x")), out.messages)
        assertTrue(out.running)
    }

    @Test
    fun aMessageThatIsAlreadyShownIsNotAddedTwiceWhenItsTurnEnds() {
        // The chat was reloaded after a lag and already holds the saved reply.
        val reloaded = ChatUiState(threadId = "t1", live = LiveReply(text = "Done."), messages = listOf(UiMessage("m1", Speaker.User, "hello"), UiMessage("r1", Speaker.Reply, "Done.")))
        val out = ChatReducer.apply(reloaded, ChatEvent.TurnEnd("t1", "r1", false), emptySet())
        assertEquals(listOf("m1", "r1"), out.messages.map { it.id })
        assertNull(out.live)
    }

    @Test
    fun theSavedQuestionAppearsOnceWhenTheChatWasReloadedBeforeItsTurnStarted() {
        val s = ChatUiState(messages = listOf(UiMessage("m1", Speaker.User, "hello"), UiMessage("c1", Speaker.User, "hello", sending = true)))
        val out = ChatReducer.apply(s, ChatEvent.TurnStart("t1", "c1", saved), setOf("c1"))
        assertEquals(listOf("m1"), out.messages.map { it.id })
    }

    @Test
    fun otherChatsAndOtherPeoplesQuestionsAreIgnoredOrAdded() {
        val open = ChatUiState(threadId = "t1")
        assertEquals(open, ChatReducer.apply(open, ChatEvent.Text("t2", "x"), emptySet()))
        val fromAnotherTab = ChatReducer.apply(open, ChatEvent.TurnStart("t1", "other", saved), emptySet())
        assertEquals(listOf(UiMessage("m1", Speaker.User, "hello", createdAt = "x")), fromAnotherTab.messages)
    }

    @Test
    fun aReplyStreamsThroughStepsAndEndsAsOneMessage() {
        var s = ChatReducer.apply(ChatUiState(threadId = "t1"), ChatEvent.TurnStart("t1", null, saved), emptySet())
        s = ChatReducer.apply(s, ChatEvent.ToolStarted("t1", ToolStep("c1", "task_list", "{}", null, null, StepWords("tasks_checked"))), emptySet())
        assertEquals(StepLine(R.string.step_tasks_checked), s.live?.headline)
        s = ChatReducer.apply(s, ChatEvent.ToolFinished("t1", "c1", "2 tasks"), emptySet())
        s = ChatReducer.apply(s, ChatEvent.Text("t1", "Two "), emptySet())
        s = ChatReducer.apply(s, ChatEvent.Text("t1", "tasks."), emptySet())
        s = ChatReducer.apply(s, ChatEvent.TurnEnd("t1", "m2", false), emptySet())
        assertNull(s.live)
        val reply = s.messages.last()
        assertEquals("Two tasks.", reply.text)
        assertEquals(1, reply.tools.size)
        assertFalse(s.failed)
    }

    @Test
    fun aTurnThatEndsWithNothingMarksTheReplyFailedUnlessStopped() {
        val running = ChatUiState(threadId = "t1", live = LiveReply())
        assertTrue(ChatReducer.apply(running, ChatEvent.TurnEnd("t1", null, false), emptySet()).failed)
        assertFalse(ChatReducer.apply(running, ChatEvent.TurnEnd("t1", null, true), emptySet()).failed)
    }

    @Test
    fun aMessagePostedByTheServerIsNotAFailedReply() {
        val idle = ChatUiState(threadId = "t1", messages = listOf(UiMessage("u1", Speaker.User, "hi")))
        val out = ChatReducer.apply(idle, ChatEvent.TurnEnd("t1", "m9", false), emptySet())
        assertEquals(idle, out)
    }

    @Test
    fun anEditElsewhereReplacesTheQuestionAndWhatFollowedIt() {
        val open = ChatUiState(
            threadId = "t1",
            messages = listOf(UiMessage("u1", Speaker.User, "first"), UiMessage("r1", Speaker.Reply, "answer"), UiMessage("u2", Speaker.User, "second"), UiMessage("r2", Speaker.Reply, "again")),
        )
        val saved = StoredMessage("u3", "t1", "user", "second, edited", "", emptyList(), false)
        val out = ChatReducer.apply(open, ChatEvent.TurnStart("t1", "other", saved, replaceFrom = "u2"), emptySet())
        assertEquals(listOf("u1", "r1", "u3"), out.messages.map { it.id })
    }

    private fun step(name: String, key: String? = null, vararg params: Pair<String, String>) =
        ToolStep("c", name, null, null, null, key?.let { StepWords(it, params.toMap()) })

    @Test
    fun toolWordsDrawTheLineHqSent() {
        assertEquals(StepLine(R.string.step_note_read_named, listOf("Roadmap")), ToolWords.line(step("vault_read", "note_read_named", "note" to "Roadmap")))
        assertEquals(StepLine(R.string.step_tasks_checked), ToolWords.line(step("task_list", "tasks_checked")))
        assertEquals(
            StepLine(R.string.step_helper_one_goal, listOf("coder", "Draft it")),
            ToolWords.line(step("spawn_subagents", "helper_one_goal", "goal" to "Draft it", "name" to "coder")),
        )
    }

    @Test
    fun aStepWithNoWordsOrUnknownOnesStillNamesItsTool() {
        assertEquals(StepLine(R.string.step_used, listOf("system clock")), ToolWords.line(step("system_clock")))
        assertEquals(StepLine(R.string.step_used, listOf("new thing")), ToolWords.line(step("new_thing", "from_a_newer_hq")))
    }

    @Test
    fun theGatewayCallIsReadAsTheToolItCalls() {
        val (name, args) = ToolWords.call(ToolStep("c", "hq_call", "{\"tool\":\"web_fetch\",\"args\":{\"url\":\"https://example.com\"}}", null, null))
        assertEquals("web_fetch", name)
        assertEquals("https://example.com", args?.optString("url"))
    }

    @Test
    fun aRunOfTheSameLineIsSaidOnce() {
        val tasks = step("task_list", "tasks_checked")
        val lines = ToolWords.lines(listOf(tasks, tasks, step("web_search", "web_search_for", "query" to "a"), tasks))
        assertEquals(
            listOf(StepLine(R.string.step_tasks_checked), StepLine(R.string.step_web_search_for, listOf("a")), StepLine(R.string.step_tasks_checked)),
            lines,
        )
    }

    @Test
    fun chatsAreGroupedByDay() {
        val now = Instant.parse("2026-10-21T12:00:00Z")
        assertEquals(Group.Today, ChatTime.group("2026-10-21T01:00:00Z", now, ZoneOffset.UTC))
        assertEquals(Group.Yesterday, ChatTime.group("2026-10-20T23:00:00Z", now, ZoneOffset.UTC))
        assertEquals(Group.Week, ChatTime.group("2026-10-17T10:00:00Z", now, ZoneOffset.UTC))
        assertEquals(Group.Older, ChatTime.group("2026-09-01T10:00:00Z", now, ZoneOffset.UTC))
        assertEquals("3m ago", ChatTime.age("2026-10-21T11:57:00Z", now))
    }

    @Test
    fun timesAsHqWritesThemAreRead() {
        // hq stores Rust's to_rfc3339(): an offset and fractional seconds, never a Z.
        val now = Instant.parse("2026-10-21T12:00:00Z")
        assertEquals(Group.Today, ChatTime.group("2026-10-21T01:00:00.123456+00:00", now, ZoneOffset.UTC))
        assertEquals("3m ago", ChatTime.age("2026-10-21T11:56:59.5+00:00", now))
    }

    private fun said(id: String) = UiMessage(id, Speaker.Reply, id, emptyList())

    @Test fun `a reload keeps the older pages it joins up with`() {
        val current = listOf(said("a"), said("b"), said("c"), said("d"))
        val latest = listOf(said("c"), said("d"), said("e"))
        assertEquals(listOf("a", "b", "c", "d", "e"), ChatReducer.mergeLatest(current, latest, pageWasFull = true).map { it.id })
    }

    @Test fun `a page that does not join up, or holds everything, replaces what was there`() {
        val current = listOf(said("a"), said("b"))
        assertEquals(listOf("x", "y"), ChatReducer.mergeLatest(current, listOf(said("x"), said("y")), pageWasFull = true).map { it.id })
        assertEquals(listOf("b"), ChatReducer.mergeLatest(current, listOf(said("b")), pageWasFull = false).map { it.id })
    }
    @Test fun `a reload keeps the messages that did not change as the very same objects`() {
        val a = said("a"); val b = said("b")
        val out = ChatReducer.mergeLatest(listOf(a, b), listOf(said("a"), said("b").copy(starred = true), said("c")), pageWasFull = false)
        assertTrue(out[0] === a)
        assertFalse(out[1] === b)
        assertTrue(out[1].starred)
        assertEquals(listOf("a", "b", "c"), out.map { it.id })
    }

    @Test fun `a reload that changes nothing gives back the list it already had`() {
        val current = listOf(said("a"), said("b"))
        assertTrue(ChatReducer.mergeLatest(current, listOf(said("a"), said("b")), pageWasFull = false) === current)
    }
}
