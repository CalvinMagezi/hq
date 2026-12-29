package example.hq.spike

import example.hq.spike.WorkWakeRules.Action
import example.hq.spike.WorkWakeRules.Hold
import example.hq.spike.WorkWakeRules.Work
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.helperRows
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** Robolectric because the edge phase rule lives in [example.hq.spike.edge.EdgeProgressNotification], whose colours need the Android runtime. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [33])
class WorkWakeTest {
    private val t0 = 1_800_000_000_000L
    private val busy = Work(helpers = 1, edge = 0)
    private val none = Work(helpers = 0, edge = 0)

    private fun session(id: String, status: String = "running", alive: String = "true", reachable: Boolean = true, archived: Boolean = false) =
        """{"id":"$id","harness":"claude-code","status":"$status","alive":$alive,"reachable":$reachable,"archived":$archived}"""

    private fun rows(vararg sessions: String) = helperRows("""{"sessions":[${sessions.joinToString(",")}]}""")

    @Test fun aLookWhileHqIsStillStartingFailsQuietly() {
        var failed: Exception? = null
        val work = WorkWakeRules.look({ throw HqUnavailable("hq has not shown it is the phone's HQ yet") }) { failed = it }
        assertEquals(null, work)
        assertTrue(failed is HqUnavailable)
    }

    @Test(expected = InterruptedException::class) fun anInterruptedLookStillEndsTheLoop() {
        WorkWakeRules.look({ throw InterruptedException() }) {}
    }

    @Test fun nothingIsHeldWhileThereIsNoWork() {
        val s = WorkWakeRules.step(Hold.None, none, t0)
        assertEquals(Action.None, s.action)
        assertEquals(Hold.None, s.hold)
    }

    @Test fun workTakesTheLockOnceThenRenewsIt() {
        val first = WorkWakeRules.step(Hold.None, busy, t0)
        assertEquals(Action.Acquire, first.action)
        assertEquals(t0, first.hold.since)
        val next = WorkWakeRules.step(first.hold, busy, t0 + WorkWakeRules.RENEW_MS)
        assertEquals(Action.Renew, next.action)
        assertEquals("a renewal does not restart the stretch", t0, next.hold.since)
    }

    @Test fun aReplyBeingWrittenKeepsThePhoneAwakeWithNoHelpers() {
        val replying = Work(helpers = 0, edge = 0, turns = 1)
        val first = WorkWakeRules.step(Hold.None, replying, t0)
        assertEquals(Action.Acquire, first.action)
        assertEquals(Action.Release, WorkWakeRules.step(first.hold, none, t0 + 60_000).action)
    }

    @Test fun aReplyStartingOrEndingIsNoticed() {
        assertTrue(WorkWakeRules.turnMoved("""{"thread_id":"t1","type":"turn_start"}"""))
        assertTrue(WorkWakeRules.turnMoved("""{"thread_id":"t1","type":"turn_end"}"""))
        assertFalse(WorkWakeRules.turnMoved("""{"text":"\"type\":\"turn_start\"","type":"text_delta"}"""))
    }

    @Test fun theLockGoesWhenTheWorkEnds() {
        val held = WorkWakeRules.step(Hold.None, busy, t0).hold
        val end = WorkWakeRules.step(held, none, t0 + 60_000)
        assertEquals(Action.Release, end.action)
        assertEquals(Hold.None, end.hold)
    }

    @Test fun oneStretchIsCappedAndStaysOffWhileTheSameWorkGoesOn() {
        val held = WorkWakeRules.step(Hold.None, busy, t0).hold
        val justUnder = WorkWakeRules.step(held, busy, t0 + WorkWakeRules.STRETCH_CAP_MS - 1)
        assertEquals(Action.Renew, justUnder.action)
        val atCap = WorkWakeRules.step(held, busy, t0 + WorkWakeRules.STRETCH_CAP_MS)
        assertEquals(Action.Release, atCap.action)
        assertTrue(atCap.hold.capped)
        // Hours later the same helper is still listed: the lock is not taken again.
        val later = WorkWakeRules.step(atCap.hold, busy, t0 + WorkWakeRules.STRETCH_CAP_MS * 3)
        assertEquals(Action.None, later.action)
        assertTrue(later.hold.capped)
    }

    @Test fun aCappedStretchIsForgottenOnlyWhenAllWorkHasEnded() {
        val capped = Hold(t0, true)
        val quiet = WorkWakeRules.step(capped, none, t0 + WorkWakeRules.STRETCH_CAP_MS + 1)
        assertEquals("the lock was already let go, so there is nothing to release again", Action.Release, quiet.action)
        assertEquals(Hold.None, quiet.hold)
        val fresh = WorkWakeRules.step(quiet.hold, busy, t0 + WorkWakeRules.STRETCH_CAP_MS + 2)
        assertEquals(Action.Acquire, fresh.action)
        assertFalse(fresh.hold.capped)
    }

    @Test fun anEdgeSessionAloneKeepsTheLock() {
        assertEquals(Action.Acquire, WorkWakeRules.step(Hold.None, Work(helpers = 0, edge = 2), t0).action)
    }

    @Test fun aLeaseIsLongerThanTheLookGapSoOneMissedLookStillCovers() {
        assertTrue(WorkWakeRules.LEASE_MS > WorkWakeRules.RENEW_MS)
        assertTrue(WorkWakeRules.LEASE_MS >= WorkWakeRules.RENEW_MS + 2 * WorkWakeRules.MIN_GAP_MS)
        assertTrue(WorkWakeRules.STRETCH_CAP_MS > WorkWakeRules.LEASE_MS)
    }

    @Test fun waitsAreShortOnlyWhileHolding() {
        assertEquals(WorkWakeRules.RENEW_MS, WorkWakeRules.waitMs(true))
        assertEquals(WorkWakeRules.IDLE_CEILING_MS, WorkWakeRules.waitMs(false))
        assertTrue(WorkWakeRules.IDLE_CEILING_MS > WorkWakeRules.RENEW_MS)
    }

    @Test fun onlyHelpersHqCanReachAndThatHaveNotEndedCount() {
        val list = rows(
            session("a"),
            session("b", status = "stopped"),
            session("c", alive = "false"),
            session("d", reachable = false, alive = "null"),
            session("e", archived = true),
            session("f", alive = "null"),
        )
        // a runs; f is running with no word on the agent (alive unknown) and its computer answers, so it counts too.
        assertEquals(2, WorkWakeRules.liveHelpers(list))
        assertEquals(0, WorkWakeRules.liveHelpers(emptyList()))
    }

    @Test fun edgeSessionsWaitingOnCiOrEndedDoNotCount() {
        val phases = listOf("cloning", "editing", "publishing", "waiting_ci", "diagnosing_ci", "fixing_ci", "ready_for_review", "blocked", "stopped", "handed_over", "gone")
        assertEquals(5, WorkWakeRules.liveEdge(phases))
        assertEquals(0, WorkWakeRules.liveEdge(emptyList()))
    }

    @Test fun onlyTheSmallHelperFramesRingTheLoop() {
        assertTrue(WorkWakeRules.helpersMoved("""{"type":"helpers:change"}"""))
        assertTrue(WorkWakeRules.helpersMoved("""{"id":"s1","type":"session:changed"}"""))
        assertFalse(WorkWakeRules.helpersMoved("""{"type":"notes:change"}"""))
        assertFalse(WorkWakeRules.helpersMoved("""{"type":"reply_so_far","content":"${"x".repeat(700)} helpers:change"}"""))
    }
}
