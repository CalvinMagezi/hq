package example.hq.spike.ui.chat

import example.hq.spike.data.NoticeMeta
import example.hq.spike.data.ToolStep
import example.hq.spike.data.WatchedSession
import example.hq.spike.data.WorkKind
import example.hq.spike.data.WorkMeta
import example.hq.spike.data.WorkStamp
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class WorkRowsTest {
    private var n = 0

    private fun reply(text: String, work: WorkMeta = WorkMeta(), tools: List<ToolStep> = emptyList(), quick: List<String> = emptyList()) =
        UiMessage("m${++n}", Speaker.Reply, text, tools, quickReplies = quick, work = work)

    private fun user(text: String) = UiMessage("m${++n}", Speaker.User, text)

    private fun stamped(text: String, session: String, kind: WorkKind = WorkKind.DriverUpdate) =
        reply(text, WorkMeta(work = WorkStamp(session, null, null, kind)))

    private fun kinds(items: List<ChatItem>) = items.map { if (it is ChatItem.Work) "work" else "bubble" }

    @Test fun consecutiveLinesOfOneSessionAreOneRow() {
        val items = WorkRows.build(listOf(stamped("Sent to hs-claude-abc123", "s1"), stamped("Left it working", "s1"), stamped("Finished a turn", "s1")))
        assertEquals(1, items.size)
        assertEquals(3, (items.single() as ChatItem.Work).messages.size)
    }

    @Test fun aPlainExchangeSplitsTheRunAndKeepsItsOwnBubbles() {
        val items = WorkRows.build(listOf(stamped("a", "s1"), user("Hello"), reply("Hi"), stamped("b", "s1")))
        assertEquals(listOf("work", "bubble", "bubble", "work"), kinds(items))
    }

    @Test fun groupsBySessionElseTaskAndTwoSessionsAreTwoRows() {
        val side = reply("x", WorkMeta(work = WorkStamp(null, "k1", null, WorkKind.Side)))
        val coder = reply("y", WorkMeta(work = WorkStamp(null, "k1", null, WorkKind.CoderResult)))
        val items = WorkRows.build(listOf(stamped("a", "s1"), stamped("b", "s2"), side, coder))
        assertEquals(listOf("s1", "s2", "k1"), items.map { (it as ChatItem.Work).groupKey })
    }

    @Test fun aReplyAFinishedTaskAndAnUnknownKindStayBubbles() {
        val items = WorkRows.build(listOf(stamped("a", "s1", WorkKind.DriverReply), stamped("b", "s1", WorkKind.TaskDone), stamped("c", "s1", WorkKind.Other)))
        assertEquals(listOf("bubble", "bubble", "bubble"), kinds(items))
    }

    @Test fun aCardThatAsksTheOwnerSomethingIsNeverFolded() {
        val ask = reply("Restart it?", WorkMeta(work = WorkStamp("s1", null, null, WorkKind.Side)), quick = listOf("Yes", "No"))
        assertNull(WorkRows.memberOf(ask))
    }

    @Test fun theDriveOnLineIsSaidOncePerSession() {
        fun on(s: String) = reply("HQ started driving a session for this chat", WorkMeta(work = WorkStamp(s, null, null, WorkKind.DriveOn), notice = NoticeMeta("drive_on", s, null)))
        val items = WorkRows.build(listOf(on("s1"), stamped("a", "s1"), on("s1"), user("Hello"), on("s1"), on("s2")))
        val lines = items.filterIsInstance<ChatItem.Work>().flatMap { it.messages }.filter { it.work.notice?.kind == "drive_on" }
        assertEquals(2, lines.size)
        assertEquals(listOf("s1", "s2"), lines.map { it.work.work?.sessionId })
    }

    @Test fun rowsWrittenBeforeTheStampFallBackToTheDriverMetaAndTheNotice() {
        val old = reply("Sent to hs-claude-abc123", WorkMeta(driverSession = "s1"))
        val withSteps = reply("Done.", WorkMeta(driverSession = "s1"), tools = listOf(ToolStep("a", "vault_read", null, null, null)))
        val on = reply("HQ started driving", WorkMeta(notice = NoticeMeta("drive_on", "s1", null)))
        assertEquals("s1", WorkRows.memberOf(old)?.key)
        assertNull(WorkRows.memberOf(withSteps))
        assertEquals(WorkKind.DriveOn, WorkRows.memberOf(on)?.kind)
    }

    @Test fun aRunMergesAcrossTheJoinOfTwoLoadedPages() {
        val older = listOf(stamped("a", "s1"))
        val newer = listOf(stamped("b", "s1"), stamped("c", "s1"))
        assertEquals(1, WorkRows.build(older + newer).size)
    }

    @Test fun aMessageStillBeingSentIsNeverFolded() {
        val waiting = UiMessage("local-1", Speaker.Reply, "x", queued = true, work = WorkMeta(work = WorkStamp("s1", null, null, WorkKind.DriverUpdate)))
        assertNull(WorkRows.memberOf(waiting))
    }

    @Test fun theCountLeavesOutTheDriveOnLineAndTheLatestLineIsPlainAndShort() {
        val on = reply("HQ started driving", WorkMeta(work = WorkStamp("s1", null, null, WorkKind.DriveOn)))
        val a = stamped("**Left** [it](http://x.test) working", "s1")
        assertEquals(1, WorkRows.updateCount(listOf(on, a)))
        assertEquals("Left it working", WorkRows.latestLine(listOf(on, a)))
        assertEquals(90, WorkRows.latestLine(listOf(stamped("x".repeat(200), "s1"))).length)
        assertEquals("", WorkRows.latestLine(emptyList()))
    }

    @Test fun aRowStandsOnItsFirstMessageSoItKeepsItsKeyWhileItGrows() {
        val first = stamped("a", "s1")
        val one = WorkRows.build(listOf(first)).single() as ChatItem.Work
        val two = WorkRows.build(listOf(first, stamped("b", "s1"))).single() as ChatItem.Work
        assertEquals(one.key, two.key)
    }

    @Test fun aJumpToAMessageInsideARowLandsOnTheRow() {
        val a = stamped("a", "s1")
        val b = stamped("b", "s1")
        val c = user("hi")
        val items = WorkRows.build(listOf(a, b, c))
        assertEquals(0, WorkRows.indexOfMessage(items, b.id))
        assertEquals(1, WorkRows.indexOfMessage(items, c.id))
        assertEquals(-1, WorkRows.indexOfMessage(items, "missing"))
    }

    private fun session(id: String, label: String, running: Boolean, status: String) =
        WatchedSession(id, label, "claude", status, running, drive = true, pendingWake = false, taskDisplayId = null)

    @Test fun aWorkingHelperRunsAndItsLabelIsTheName() {
        val sessions = listOf(session("s1", "website UX", true, "working"), session("s2", "", true, "done"))
        assertEquals(WorkInfo("website UX", true), WorkRows.info(sessions, "s1"))
        assertTrue(WorkRows.info(sessions, "s1").running)
    }

    @Test fun aDoneHelperAndOneHqCannotFindAreNotDrawnAsRunning() {
        val sessions = listOf(session("s2", "", true, "done"))
        assertEquals(WorkInfo("claude", false), WorkRows.info(sessions, "s2"))
        assertFalse(WorkRows.info(sessions, "gone").running)
        assertNull(WorkRows.info(sessions, null).name)
    }
}
