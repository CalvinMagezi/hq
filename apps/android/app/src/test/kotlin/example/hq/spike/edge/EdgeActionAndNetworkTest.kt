package example.hq.spike.edge

import android.app.RemoteInput
import android.content.Context
import android.content.Intent
import android.os.Bundle
import androidx.test.core.app.ApplicationProvider
import example.hq.spike.data.ChatEvent
import example.hq.spike.ui.shell.Links
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [33])
class EdgeActionAndNetworkTest {
    private val context: Context get() = ApplicationProvider.getApplicationContext()

    @After
    fun tearDown() {
        EdgeActionReceiver.dispatcher = EdgeActionReceiver.LocalDaemonDispatcher
    }

    @Test
    fun remoteInputSteerActionDispatchesToDaemon() {
        val latch = CountDownLatch(1)
        var gotSession: String? = null
        var gotText: String? = null
        EdgeActionReceiver.dispatcher = object : EdgeActionReceiver.Dispatcher {
            override fun steer(context: Context, sessionId: String, text: String): Boolean {
                gotSession = sessionId
                gotText = text
                latch.countDown()
                return true
            }

            override fun stop(context: Context, sessionId: String): Boolean = false
        }

        val intent = Intent(context, EdgeActionReceiver::class.java)
            .setAction(EdgeActionReceiver.ACTION_STEER)
            .putExtra(EdgeActionReceiver.EXTRA_SESSION_ID, "hs-edge-steer")
        val results = Bundle().apply {
            putCharSequence(EdgeActionReceiver.KEY_STEER_TEXT, "Keep changes inside src/auth.rs")
        }
        val remoteInput = RemoteInput.Builder(EdgeActionReceiver.KEY_STEER_TEXT).build()
        RemoteInput.addResultsToIntent(arrayOf(remoteInput), intent, results)

        EdgeActionReceiver().onReceive(context, intent)
        assertTrue("steer dispatcher called", latch.await(3, TimeUnit.SECONDS))
        assertEquals("hs-edge-steer", gotSession)
        assertEquals("Keep changes inside src/auth.rs", gotText)
    }

    @Test
    fun stopActionDispatchesToDaemon() {
        val latch = CountDownLatch(1)
        var stoppedSession: String? = null
        EdgeActionReceiver.dispatcher = object : EdgeActionReceiver.Dispatcher {
            override fun steer(context: Context, sessionId: String, text: String): Boolean = false
            override fun stop(context: Context, sessionId: String): Boolean {
                stoppedSession = sessionId
                latch.countDown()
                return true
            }
        }

        val intent = Intent(context, EdgeActionReceiver::class.java)
            .setAction(EdgeActionReceiver.ACTION_STOP)
            .putExtra(EdgeActionReceiver.EXTRA_SESSION_ID, "hs-edge-stop")

        EdgeActionReceiver().onReceive(context, intent)
        assertTrue("stop dispatcher called", latch.await(3, TimeUnit.SECONDS))
        assertEquals("hs-edge-stop", stoppedSession)
    }

    @Test
    fun networkControllerResendsAStateTheDaemonDidNotTake() {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val taken = CountDownLatch(1)
        var attempts = 0
        val controller = EdgeNetworkController(scope, firstRetryMs = 1L) { _ ->
            attempts++
            check(attempts > 2) { "daemon unreachable" }
            taken.countDown()
        }

        controller.onNetworkStateChanged(true)

        assertTrue(taken.await(3, TimeUnit.SECONDS))
        assertEquals(3, attempts)
        scope.cancel()
    }

    @Test
    fun networkControllerNotifiesDaemonOnLossAndRecoveryWithoutRetryStorms() {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)
        val sent = mutableListOf<Boolean>()
        val controller = EdgeNetworkController(scope) { online -> sent += online }

        controller.onNetworkStateChanged(true)
        controller.onNetworkStateChanged(true) // duplicate ignored
        controller.onNetworkStateChanged(false)
        controller.onNetworkStateChanged(false) // duplicate loss ignored (no storm)
        controller.onNetworkStateChanged(true)

        assertEquals(listOf(true, false, true), sent)
        assertTrue(controller.online.value)
        scope.cancel()
    }

    @Test
    fun coordinatorConsumesEventStreamWithZeroWakeLocksAndCachesDiff() {
        val posted = mutableListOf<ChatEvent.EdgeProgress>()
        val coordinator = EdgeProgressCoordinator(context) { _, ev -> posted += ev }
        val frame = """
            {
              "type": "edge:progress",
              "session_id": "hs-edge-9",
              "phase": "waiting_ci",
              "repo": "owner/hq",
              "branch": "hq/fix",
              "files_touched": ["src/a.rs"],
              "files_touched_count": 1,
              "started_at": 1700000000,
              "pr_url": "https://github.com/owner/hq/pull/12",
              "owner_thread": "th-1",
              "network_paused": false,
              "diff": {
                "files": 2,
                "added": 5,
                "removed": 2,
                "changed": [
                  {"path": "src/a.rs", "kind": "modified", "added": 5, "removed": 2},
                  {"path": "docs/b.md", "kind": "added", "added": 0, "removed": 0}
                ],
                "approved_out_of_scope": [],
                "out_of_scope": ["src/a.rs"]
              }
            }
        """.trimIndent()

        val parsed = ChatEvent.parse(frame) as? ChatEvent.EdgeProgress
        assertNotNull(parsed)
        coordinator.onEvent(parsed!!)

        assertEquals(1, posted.size)
        assertTrue(coordinator.isCpuIdle("hs-edge-9"))
        val diff = coordinator.diffFor("hs-edge-9")
        assertEquals(5, diff?.totalAdded)
        assertEquals(2, diff?.filesChanged)
        assertEquals(listOf(true, false), diff?.files?.map { it.outOfScope })

        val link = Links.parse("hq://helpers/hs-edge-9?diff=1")
        assertNotNull(link)
        assertEquals("hs-edge-9", link?.id)
        assertTrue(link?.reviewDiff == true)
        assertFalse(Links.parse("hq://helpers/hs-edge-9")?.reviewDiff == true)
    }
}
