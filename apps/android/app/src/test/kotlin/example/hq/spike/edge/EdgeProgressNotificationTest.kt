package example.hq.spike.edge

import android.app.Notification
import android.content.Context
import androidx.test.core.app.ApplicationProvider
import example.hq.spike.data.ChatEvent
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
class EdgeProgressNotificationTest {
    private val context: Context get() = ApplicationProvider.getApplicationContext()

    private fun event(
        phase: String,
        filesCount: Int = 2,
        startedAtSec: Long = 1_700_000_000L,
        prUrl: String? = null,
        blockedReason: String? = null,
        ownerThread: String? = "th-42",
        networkPaused: Boolean = false,
    ) = ChatEvent.EdgeProgress(
        sessionId = "hs-edge-011",
        phase = phase,
        repo = "owner/hq",
        branch = "hq/edge-011",
        filesTouched = (1..filesCount).map { "src/file$it.kt" },
        filesTouchedCount = filesCount,
        startedAtSec = startedAtSec,
        prUrl = prUrl,
        blockedReason = blockedReason,
        ownerThread = ownerThread,
        networkPaused = networkPaused,
        diffSummary = null,
    )

    @Test
    @Config(sdk = [33])
    fun mapsAllPhasesConsistentlyAcrossLifecycle() {
        val nowMs = 1_700_000_085_000L // 1m 25s elapsed
        val cases = listOf(
            Triple("cloning", 0, 10),
            Triple("editing", 1, 30),
            Triple("publishing", 2, 50),
            Triple("waiting_ci", 3, 70),
            Triple("fixing_ci", 3, 80),
            Triple("ready_for_review", 4, 100),
            Triple("blocked", 3, 100),
            Triple("stopped", 3, 100),
        )
        for ((phase, expectedStage, expectedProgress) in cases) {
            val terminal = phase == "ready_for_review" || phase == "blocked" || phase == "stopped"
            val model = EdgeProgressNotification.mapState(
                context,
                event(phase = phase, blockedReason = if (phase == "blocked") "CI failed" else null),
                nowMs = nowMs,
            )
            assertEquals("stage for $phase", expectedStage, model.stageIndex)
            assertEquals("progress for $phase", expectedProgress, model.progress)
            assertEquals("ongoing for $phase", !terminal, model.ongoing)
            assertEquals("terminal for $phase", terminal, model.terminal)
            assertEquals("quick actions for $phase", !terminal, model.showQuickActions)
            assertEquals("completion actions for $phase", terminal, model.showCompletionActions)
            assertFalse("never holds wake lock in $phase", model.holdWakeLock)
            if (phase == "waiting_ci") {
                assertTrue("waiting_ci is CPU idle", model.cpuIdlePhase)
            }
            if (!terminal) {
                assertTrue("body includes files touched for $phase", model.body.contains("2 files"))
                assertTrue("body includes elapsed time for $phase", model.body.contains("1m 25s"))
            }
        }
    }

    @Test
    @Config(sdk = [33])
    fun api33CompatFallbackBuildsOngoingProgressAndMidFlightQuickActions() {
        val nowMs = 1_700_000_065_000L // 1m 05s
        val notif = EdgeProgressNotification.build(
            context,
            event(phase = "editing", filesCount = 3),
            nowMs = nowMs,
            sdkInt = 33,
        )
        assertTrue((notif.flags and Notification.FLAG_ONGOING_EVENT) != 0)
        assertEquals(100, notif.extras.getInt(Notification.EXTRA_PROGRESS_MAX))
        assertEquals(30, notif.extras.getInt(Notification.EXTRA_PROGRESS))
        val text = notif.extras.getCharSequence(Notification.EXTRA_TEXT)?.toString().orEmpty()
        assertTrue(text.contains("Editing"))
        assertTrue(text.contains("3 files"))
        assertTrue(text.contains("1m 05s"))

        val actions = notif.actions.orEmpty()
        assertEquals(2, actions.size)
        assertEquals("Steer", actions[0].title.toString())
        assertNotNull(actions[0].remoteInputs)
        assertEquals(EdgeActionReceiver.KEY_STEER_TEXT, actions[0].remoteInputs!![0].resultKey)
        assertEquals("Stop", actions[1].title.toString())
    }

    @Test
    @Config(sdk = [33])
    fun api33CompletionShowsReviewDiffAndOpenChatNeverAutoMerge() {
        val notif = EdgeProgressNotification.build(
            context,
            event(phase = "ready_for_review", prUrl = "https://github.com/owner/hq/pull/99"),
            nowMs = 1_700_000_120_000L,
            sdkInt = 33,
        )
        assertTrue((notif.flags and Notification.FLAG_ONGOING_EVENT) == 0)
        val actions = notif.actions.orEmpty()
        assertEquals(2, actions.size)
        assertEquals("Review Diff", actions[0].title.toString())
        assertEquals("Open Chat", actions[1].title.toString())
        assertFalse(actions.any { it.title.toString().contains("Merge", ignoreCase = true) })
    }

    @Test
    @Config(sdk = [36])
    fun api36UsesProgressStyleLiveUpdatesWithFiveSegments() {
        assertTrue(EdgeProgressNotification.usesProgressStyle(36))
        assertFalse(EdgeProgressNotification.usesProgressStyle(35))
        assertFalse(EdgeProgressNotification.usesProgressStyle(33))
        assertFalse(EdgeProgressNotification.usesProgressStyle(31))

        val nowMs = 1_700_000_090_000L
        val activeModel = EdgeProgressNotification.mapState(
            context,
            event(phase = "waiting_ci", filesCount = 1),
            nowMs = nowMs,
        )
        val activeSpec = EdgeProgressNotification.progressStyleSpec(activeModel)
        assertTrue(activeSpec.ongoing)
        assertEquals(70, activeSpec.progress)
        assertEquals("CI", activeSpec.shortCriticalText)
        assertEquals(5, activeSpec.segments.size)
        assertEquals(100, activeSpec.segments.sumOf { it.length })
        val built = EdgeProgressNotification.build(context, event(phase = "waiting_ci"), nowMs = nowMs, sdkInt = 36)
        assertEquals(Notification.ProgressStyle::class.java.name, built.extras.getString(Notification.EXTRA_TEMPLATE))
        assertTrue(built.extras.getBoolean("android.requestPromotedOngoing"))
        assertTrue(activeModel.showQuickActions)
        assertFalse(activeModel.showCompletionActions)

        val doneModel = EdgeProgressNotification.mapState(
            context,
            event(phase = "ready_for_review", prUrl = "https://github.com/owner/hq/pull/101"),
            nowMs = nowMs,
        )
        val doneSpec = EdgeProgressNotification.progressStyleSpec(doneModel)
        assertFalse(doneSpec.ongoing)
        assertEquals(100, doneSpec.progress)
        assertEquals("Review", doneSpec.shortCriticalText)
        assertEquals(5, doneSpec.segments.size)
        assertFalse(doneModel.showQuickActions)
        assertTrue(doneModel.showCompletionActions)
    }

    @Test
    @Config(sdk = [33])
    fun networkPausedShowsPausedOfflineLabel() {
        val model = EdgeProgressNotification.mapState(
            context,
            event(phase = "publishing", networkPaused = true),
            nowMs = 1_700_000_040_000L,
        )
        assertTrue(model.networkPaused)
        assertEquals("Paused (offline)", model.phaseLabel)
        assertEquals("Offline", model.shortStatus)
    }
}
