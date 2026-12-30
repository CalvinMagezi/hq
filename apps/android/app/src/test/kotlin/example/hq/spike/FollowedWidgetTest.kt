package example.hq.spike

import android.appwidget.AppWidgetManager
import android.content.Context
import androidx.test.core.app.ApplicationProvider
import example.hq.spike.bridge.FollowSession
import example.hq.spike.capture.NeedsYouWidget
import example.hq.spike.capture.OutboxSender
import example.hq.spike.capture.TasksWidget
import example.hq.spike.capture.Widgets
import java.io.File
import java.net.InetAddress
import java.net.ServerSocket
import java.time.Duration
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowSystemClock

/** While this device shows another's HQ, its widgets must say what that one says, not what this one's own HQ says. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class FollowedWidgetTest {
    private val c: Context = ApplicationProvider.getApplicationContext()
    private val followFile = File(c.filesDir, "follow")
    private lateinit var server: ServerSocket

    @Before fun start() {
        c.getSharedPreferences("widgets", Context.MODE_PRIVATE).edit().clear().commit()
        server = ServerSocket(0, 50, InetAddress.getByName("127.0.0.1"))
        Thread {
            while (!server.isClosed) {
                try {
                    server.accept().use { socket ->
                        val input = socket.getInputStream().bufferedReader()
                        val line = input.readLine() ?: return@use
                        while (input.readLine().orEmpty().isNotEmpty()) Unit
                        val body = if ("/api/tasks" in line) {
                            """{"tasks":[{"id":"t1","display_id":"HQ-007","title":"Water the plants"}],"total":1}"""
                        } else {
                            """{"notifications":[{"id":"n1","kind":"approval","title":"Run a command","state":"pending","section":"needs"},""" +
                                """{"id":"n2","kind":"update","title":"A report is ready","state":"pending"}]}"""
                        }.toByteArray()
                        socket.getOutputStream().apply {
                            write("HTTP/1.1 200 OK\r\nContent-Length: ${body.size}\r\nConnection: close\r\n\r\n".toByteArray())
                            write(body)
                            flush()
                        }
                    }
                } catch (ignored: java.io.IOException) {
                    // The socket closing at the end of a test.
                }
            }
        }.apply { isDaemon = true }.start()
        val widgets = shadowOf(AppWidgetManager.getInstance(c))
        widgets.createWidget(NeedsYouWidget::class.java, R.layout.widget_needs)
        widgets.createWidget(TasksWidget::class.java, R.layout.widget_tasks)
    }

    @After fun stop() {
        server.close()
        followFile.delete()
        FollowSession.clear()
    }

    @Test fun whatIsSavedForTheFollowedHqGoesOnlyThere() {
        val followed = "a".repeat(64)
        assertNull("not the screen it was saved for", OutboxSender.clientFor(c, followed))
        followFile.writeText(followed)
        assertNull("no bridge yet, so it waits", OutboxSender.clientFor(c, followed))
        FollowSession.set(server.localPort, "token")
        assertNotNull(OutboxSender.clientFor(c, followed))
        assertNull(OutboxSender.clientFor(c, "b".repeat(64)))
    }

    @Test fun theWidgetsTurnToTheFollowedHqAndBack() {
        // The reads are spaced out from the last one, and the test clock starts near zero.
        ShadowSystemClock.advanceBy(Duration.ofMinutes(5))
        Widgets.needs(c, 0, null)
        assertEquals(0, Widgets.needsFacts(c).count)

        followFile.writeText("a".repeat(64))
        FollowSession.set(server.localPort, "token")
        Widgets.followedNeeds(c)
        Widgets.refreshTasks(c)
        assertEquals(1, Widgets.needsFacts(c).count)
        assertEquals("Run a command", Widgets.needsFacts(c).title)
        assertEquals("Water the plants", Widgets.taskLines(c).first.single().title)

        // This device's own poll goes on while following, and must not overwrite the other's count.
        Widgets.needs(c, 0, null)
        assertEquals(1, Widgets.needsFacts(c).count)

        followFile.delete()
        FollowSession.clear()
        Widgets.needs(c, 2, "Own")
        assertEquals(2, Widgets.needsFacts(c).count)
        assertEquals("the other's tasks go with it", emptyList<Any>(), Widgets.taskLines(c).first)
    }
}
