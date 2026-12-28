package example.hq.spike.ui.chat

import android.Manifest
import android.app.Application
import android.app.Notification
import android.app.NotificationManager
import androidx.test.core.app.ApplicationProvider
import example.hq.spike.AlertPoster
import example.hq.spike.data.ChatEvent
import example.hq.spike.update.AppVisibility
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** "HQ replied" posts with no screen in memory, says what HQ said, and sounds. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class ReplyNotifierTest {
    private val c: Application = ApplicationProvider.getApplicationContext()
    private val nm get() = c.getSystemService(NotificationManager::class.java)

    @Before fun fresh() {
        shadowOf(c).grantPermissions(Manifest.permission.POST_NOTIFICATIONS)
        AlertPoster.channels(c).forEach { nm.createNotificationChannel(it) }
        nm.cancelAll()
        AppVisibility.visible = false
        AppVisibility.talking = false
    }

    private fun notifier(answer: String?) = ReplyNotifier(c, CoroutineScope(Dispatchers.Unconfined)) { answer }

    @Test fun aReplyShowsItsWordsOnTheRepliesChannel() {
        notifier("The build passed and is ready to install.").show(ChatEvent.ReplyNotice("main-1", 1, false))
        val n = shadowOf(nm).allNotifications.single()
        assertEquals(AlertPoster.REPLIES, n.channelId)
        assertEquals("The build passed and is ready to install.", n.extras.getCharSequence(Notification.EXTRA_TEXT).toString())
        assertEquals(Notification.VISIBILITY_PUBLIC, n.visibility)
    }

    @Test fun aReplyThatAsksSomethingGoesToNeedsYou() {
        notifier("Needs you: which folder?").show(ChatEvent.ReplyNotice("main-1", 1, true))
        assertEquals(AlertPoster.NEEDS, shadowOf(nm).allNotifications.single().channelId)
    }

    @Test fun nothingIsPostedWhileTheOwnerIsTalkingWithHq() {
        AppVisibility.talking = true
        notifier("Done.").show(ChatEvent.ReplyNotice("main-1", 1, false))
        assertTrue(shadowOf(nm).allNotifications.isEmpty())
    }
}
