package example.hq.spike.home

import android.content.Context
import android.content.pm.PackageInfo
import androidx.test.core.app.ApplicationProvider
import example.hq.spike.bridge.FollowSession
import example.hq.spike.capture.TaskLine
import example.hq.spike.data.HqClient
import example.hq.spike.data.helperRows
import java.io.File
import java.time.Duration
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.shadows.ShadowSystemClock

/** The launcher must keep its approvals when one of HQ's lists is slow or fails. */
@RunWith(RobolectricTestRunner::class)
class HqStateFeedTest {
    private val before = HqState(
        bridge = HqState.Bridge.Linked,
        approvals = 2,
        agents = listOf(HqState.AgentFact("s1", "Old helper", "claude", HqState.agentState("working"), null, null)),
        tasksRunning = 3,
        activeTitle = "Old task",
    )

    private fun helpers(): List<HqClient.HelperRow> = helperRows("""{"sessions":[{"id":"s2","label":"New helper","harness":"codex","status":"running","agent_status":"working"}]}""")

    private fun facts(helpers: List<HqClient.HelperRow>?, tasks: Pair<List<TaskLine>, Int>?) = HqStateFeed.Facts(helpers, tasks, null, null)

    @Test
    fun aFailedHelperListKeepsTheLastOneAndStaysLinked() {
        val after = HqStateFeed.merged(before, facts(null, listOf(TaskLine("t", "HQ-1", "New task")) to 1), emptyList())
        assertEquals(HqState.Bridge.Linked, after.bridge)
        assertEquals(before.agents, after.agents)
        assertEquals(1, after.tasksRunning)
        assertEquals("New task", after.activeTitle)
        assertEquals(2, after.approvals)
    }

    @Test
    fun aFailedTaskListKeepsTheCount() {
        val after = HqStateFeed.merged(before, facts(helpers(), null), emptyList())
        assertEquals(HqState.Bridge.Linked, after.bridge)
        assertEquals(listOf("s2"), after.agents.map { it.id })
        assertEquals(3, after.tasksRunning)
        assertEquals("Old task", after.activeTitle)
    }

    @Test
    fun offlineOnlyWhenNeitherListAnswered() {
        val after = HqStateFeed.merged(before, facts(null, null), emptyList())
        assertEquals(HqState.Bridge.Offline, after.bridge)
        assertEquals(before.agents, after.agents)
    }

    private val c: Context = ApplicationProvider.getApplicationContext()
    private val followFile = File(c.filesDir, "follow")

    private fun waiting(vararg ids: String): List<HqClient.InboxItem> = ids.map { id ->
        HqClient.InboxItem(id, "approval", "HQ wants to run a command", "ls", "pending", "2026-12-30T10:00:00Z", null, null, null, listOf("approve", "reject"))
    }

    private fun installHome() = shadowOf(c.packageManager).installPackage(PackageInfo().apply { packageName = HqStateFeed.HOME_PACKAGE })

    private fun follow(id: String = "a") = followFile.writeText(id.repeat(64))

    @After
    fun stopFollowing() {
        followFile.delete()
        FollowSession.clear()
    }

    @Test
    fun whatTheFollowedHqAsksIsOnlyOpenedFromHome() {
        val facts = HqStateFeed.Facts(helpers(), null, null, null, followedInbox = waiting("n1", "n2"))
        val after = HqStateFeed.merged(before, facts, emptyList())
        assertEquals(2, after.approvals)
        assertEquals(listOf("n1", "n2"), after.approvalItems.map { it.id })
        assertTrue(after.approvalItems.all { it.reach == "open" })
        assertTrue(after.askItems.all { it.questionId == null && it.options.isEmpty() })
    }

    @Test
    fun thisPhonesOwnApprovalsAreLeftOffHomeWhileFollowing() {
        installHome()
        HqStateFeed.approvals(c, 3, "Own")
        assertEquals(3, HqStateStore.read(c).approvals)
        follow()
        HqStateFeed.approvals(c, 0, null)
        HqStateFeed.applyInbox(c, emptyList(), failed = false)
        assertEquals(3, HqStateStore.read(c).approvals)
    }

    @Test
    fun aFailedAnswerIsStillSaidAfterTheNextRead() {
        installHome()
        HqStateFeed.applyFailure(c)
        val failedAt = HqStateStore.read(c).approvalErrorAt
        HqStateFeed.approvals(c, 1, "Own")
        assertEquals(failedAt, HqStateStore.read(c).approvalErrorAt)
        assertEquals("but not for ever", 0L, HqStateFeed.recentFailure(failedAt, failedAt + 60_000))
    }

    @Test
    fun followingAnotherPhoneWithNoSessionYetIsOfflineAndDropsTheOldFacts() {
        installHome()
        ShadowSystemClock.advanceBy(Duration.ofMinutes(1))
        follow("a")
        HqStateFeed.refreshNow(c)
        HqStateStore.update(c) { before }
        HqStateFeed.refreshNow(c)
        assertEquals(HqState.Bridge.Offline, HqStateStore.read(c).bridge)
        assertEquals(before.approvals, HqStateStore.read(c).approvals)
        follow("b")
        HqStateFeed.refreshNow(c)
        val after = HqStateStore.read(c)
        assertEquals(HqState.Bridge.Offline, after.bridge)
        assertEquals(0, after.approvals)
        assertTrue(after.agents.isEmpty())
    }

    @Test
    fun theFollowedClientChangesWithItsSession() {
        assertNull(HqStateFeed.followedClient())
        FollowSession.set(5001, "one")
        val first = HqStateFeed.followedClient()
        assertSame(first, HqStateFeed.followedClient())
        FollowSession.set(5001, "two")
        assertNotSame(first, HqStateFeed.followedClient())
    }
}
