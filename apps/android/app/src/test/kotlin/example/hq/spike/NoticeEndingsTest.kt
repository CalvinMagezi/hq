package example.hq.spike

import android.app.KeyguardManager
import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import androidx.test.core.app.ApplicationProvider
import example.hq.spike.control.ControlChip
import example.hq.spike.control.ControlState
import example.hq.spike.control.Rung
import example.hq.spike.download.DlState
import example.hq.spike.download.DownloadNotices
import example.hq.spike.download.Item
import example.hq.spike.edge.EdgeActionReceiver
import example.hq.spike.edge.EdgeProgressNotification
import example.hq.spike.measure.DataPurpose
import example.hq.spike.ui.inbox.CardIcon
import example.hq.spike.ui.inbox.CardKind
import example.hq.spike.ui.inbox.InboxCard
import example.hq.spike.watches.PhoneRule
import example.hq.spike.watches.PhoneWatch
import example.hq.spike.watches.WatchNotices
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** What is left on the shade when something has happened: where a tap goes, and which words stay until they were read. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class NoticeEndingsTest {
    private val c: Context = ApplicationProvider.getApplicationContext()
    private val nm get() = c.getSystemService(NotificationManager::class.java)

    @Before fun fresh() {
        c.getSharedPreferences("alerts", Context.MODE_PRIVATE).edit().clear().commit()
        AlertPoster.forgetPostingState()
        val keyguard = shadowOf(c.getSystemService(KeyguardManager::class.java))
        keyguard.setIsDeviceSecure(true)
        keyguard.setKeyguardLocked(false)
    }

    @After fun tearDown() {
        EdgeActionReceiver.dispatcher = EdgeActionReceiver.LocalDaemonDispatcher
    }

    private fun posted(id: Int): Notification = shadowOf(nm).getNotification(id).also { assertNotNull(it) }
    private fun title(n: Notification) = n.extras.getCharSequence(Notification.EXTRA_TITLE).toString()
    private fun body(n: Notification) = n.extras.getCharSequence(Notification.EXTRA_TEXT)?.toString().orEmpty()
    private fun link(tap: PendingIntent?) = shadowOf(tap).savedIntent.data.toString()

    private fun update(id: String) = id to JSONObject().put("id", id).put("kind", "value_item").put("title", "Backup finished")
        .put("description", "Saved.").put("state", "pending")

    @Test fun oneFoldedUpdateIsSingularAndTheLineCountsAllOfThem() {
        val first = listOf("u1", "u2", "u3", "u4")
        AlertPoster.post(c, first.associate(::update), first, 10)
        assertEquals("1 update from HQ", title(posted(NoticeIds.UPDATES_FOLDED)))
        AlertPoster.post(c, mapOf(update("u5")), listOf("u5"), 10)
        assertEquals("2 updates from HQ", title(posted(NoticeIds.UPDATES_FOLDED)))
    }

    @Test fun anAnswerThatNeedsALookStaysOnTheShade() {
        c.getSharedPreferences("alerts", Context.MODE_PRIVATE).edit().putBoolean("wrist_mode", true).commit()
        val card = InboxCard("val_old", CardKind.Approval, "Publish the note?", "To your list.", "", "", CardIcon.Info, null, true, "Allow", null, "", "pending")
        val tap = shadowOf(AnswerReceiver.intent(c, card, "approve", wrist = true)).savedIntent
        AnswerReceiver().onReceive(c, tap)
        val n = posted(AlertPoster.notificationId("val_old"))
        assertEquals("Too old to allow from here", title(n))
        assertEquals(0L, n.timeoutAfter)
    }

    @Test fun aSteerThatDidNotArriveKeepsTheWords() {
        EdgeActionReceiver.dispatcher = object : EdgeActionReceiver.Dispatcher {
            override fun steer(context: Context, sessionId: String, text: String) = false
            override fun stop(context: Context, sessionId: String) = false
        }
        val intent = Intent(c, EdgeActionReceiver::class.java).setAction(EdgeActionReceiver.ACTION_STEER)
            .putExtra(EdgeActionReceiver.EXTRA_SESSION_ID, "s-9")
        val results = android.os.Bundle().apply { putCharSequence(EdgeActionReceiver.KEY_STEER_TEXT, "Only touch the tests") }
        android.app.RemoteInput.addResultsToIntent(arrayOf(android.app.RemoteInput.Builder(EdgeActionReceiver.KEY_STEER_TEXT).build()), intent, results)
        EdgeActionReceiver().onReceive(c, intent)
        val id = EdgeProgressNotification.feedbackId("s-9")
        val until = System.currentTimeMillis() + 3_000
        while (shadowOf(nm).getNotification(id) == null && System.currentTimeMillis() < until) Thread.sleep(10)
        val n = posted(id)
        assertEquals("Couldn't reach the helper", title(n))
        assertEquals("You wrote: Only touch the tests", body(n))
        assertEquals(0L, n.timeoutAfter)
        assertEquals("hq://helpers/s-9", link(n.contentIntent))
    }

    @Test fun aTapOnADownloadOpensThePageThatHoldsIt() {
        val item = Item("d1", "AgentHQ 1.5.0", "https://example.com/a", 10_000_000, "00", DataPurpose.AppUpdates, 10_000_000, "a")
        DownloadNotices.onChange(c, item, DlState.WaitingWifi)
        DownloadNotices.onChange(c, item.copy(id = "d2", speech = true), DlState.WaitingWifi)
        assertEquals(setOf("hq://settings/update", "hq://settings/speech"), shadowOf(nm).allNotifications.map { link(it.contentIntent) }.toSet())
    }

    @Test fun aTapOnHqIsActingOpensWhatItMayDo() {
        ControlChip.sync(c, ControlState(acting = mapOf("a1" to Rung.entries.first())))
        assertEquals("hq://settings/privacy", link(shadowOf(nm).allNotifications.single().contentIntent))
    }

    @Test fun anAskToStartAWatchNeverSaysThatOneHappened() {
        val watch = PhoneWatch("w1", "Battery low", "the battery is under 20%", "pending", false, PhoneRule.Battery(example.hq.spike.watches.BatteryOn.Low, 20), "spec")
        WatchNotices.askToTurnOn(c, watch)
        val n = shadowOf(nm).allNotifications.single()
        assertEquals("Turn on a watch?", title(n.publicVersion))
    }
}
