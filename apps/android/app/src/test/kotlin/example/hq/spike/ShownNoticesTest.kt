package example.hq.spike

import android.Manifest
import android.app.Application
import android.app.NotificationManager
import android.content.Context
import androidx.test.core.app.ApplicationProvider
import example.hq.spike.bridge.FollowSession
import java.io.File
import java.net.InetAddress
import java.net.ServerSocket
import java.util.concurrent.CopyOnWriteArrayList
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** Notices from the HQ of the device this one shows, against a stand-in for it on loopback. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class ShownNoticesTest {
    private val c: Context = ApplicationProvider.getApplicationContext()
    private val nm get() = c.getSystemService(NotificationManager::class.java)
    private val follow get() = File(c.filesDir, "follow")
    private lateinit var server: ServerSocket
    private val asked = CopyOnWriteArrayList<String>()
    @Volatile private var items = emptyList<String>()
    @Volatile private var version = 1

    @Before fun start() {
        server = ServerSocket(0, 50, InetAddress.getByName("127.0.0.1"))
        Thread {
            while (!server.isClosed) {
                try {
                    server.accept().use { socket ->
                        val input = socket.getInputStream().bufferedReader()
                        input.readLine() ?: return@use
                        var match = ""
                        while (true) {
                            val header = input.readLine().orEmpty()
                            if (header.isEmpty()) break
                            if (header.startsWith("If-None-Match:", ignoreCase = true)) match = header.substringAfter(':').trim()
                        }
                        asked += match
                        val etag = "v$version"
                        val body = if (match == etag) ByteArray(0) else items.joinToString(",", """{"notifications":[""", "]}") {
                            """{"id":"$it","kind":"action_needed","title":"Publish the note?","description":"x","state":"pending","actions":["approve","reject"]}"""
                        }.toByteArray()
                        val status = if (match == etag) "304 Not Modified" else "200 OK"
                        socket.getOutputStream().apply {
                            write("HTTP/1.1 $status\r\nETag: $etag\r\nContent-Length: ${body.size}\r\nConnection: close\r\n\r\n".toByteArray())
                            write(body)
                            flush()
                        }
                    }
                } catch (e: java.io.IOException) {
                    // The test finished and closed the socket.
                }
            }
        }.apply { isDaemon = true }.start()
        shadowOf(c as Application).grantPermissions(Manifest.permission.POST_NOTIFICATIONS)
        for (channel in AlertPoster.channels(c)) nm.createNotificationChannel(channel)
        c.getSharedPreferences("alerts", Context.MODE_PRIVATE).edit().clear().commit()
        AlertPoster.forgetPostingState()
        follow.writeText("a".repeat(64))
        FollowSession.set(server.localPort, "t-shown")
    }

    @After fun stop() {
        server.close()
        follow.delete()
        FollowSession.clear()
    }

    private fun posted(id: String) = shadowOf(nm).getNotification(AlertPoster.notificationId(ShownHq.ID_PREFIX + id))

    @Test fun whatWasAlreadyWaitingIsNotAFloodAndWhatArrivesIsPosted() {
        items = listOf("old")
        Alerts.pollShown(c)
        assertNull(posted("old"))
        items = listOf("new", "old")
        version = 2
        Alerts.pollShown(c)
        assertTrue(posted("new") != null)
        assertNull(posted("old"))
        // Unchanged since: the answer's ETag is sent back and nothing is read again.
        Alerts.pollShown(c)
        assertEquals("v2", asked.last())
        assertTrue(posted("new") != null)
    }

    @Test fun theyStayWhileTheLinkIsDownAndGoWhenThatHqIsNoLongerShown() {
        Alerts.pollShown(c)
        items = listOf("new")
        version = 2
        Alerts.pollShown(c)
        FollowSession.clear()
        Alerts.pollShown(c)
        assertTrue(posted("new") != null)
        follow.delete()
        Alerts.pollShown(c)
        assertNull(posted("new"))
    }
}
