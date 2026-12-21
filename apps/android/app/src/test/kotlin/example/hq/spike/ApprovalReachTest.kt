package example.hq.spike

import android.app.KeyguardManager
import android.app.Notification
import android.content.Context
import androidx.test.core.app.ApplicationProvider
import example.hq.spike.data.ReachFacts
import example.hq.spike.home.approvalItem
import example.hq.spike.ui.inbox.CardIcon
import example.hq.spike.ui.inbox.CardKind
import example.hq.spike.ui.inbox.InboxCard
import example.hq.spike.ui.inbox.InboxWords
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** One approval, one word per place from HQ (`reach`): the shade and the launcher draw their buttons from it, and an older HQ keeps the old rules. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class ApprovalReachTest {
    private val c: Context = ApplicationProvider.getApplicationContext()
    private val line = "Claude wants to run task_delete {\"id\":\"tk-1\"}"

    @Before fun fresh() {
        c.getSharedPreferences("alerts", Context.MODE_PRIVATE).edit().clear().commit()
        AlertPoster.forgetPostingState()
        val k = shadowOf(c.getSystemService(KeyguardManager::class.java))
        k.setIsDeviceSecure(true)
        k.setKeyguardLocked(false)
    }

    private fun reach(shade: String, home: String = shade, lock: String = "open") =
        ReachFacts(mapOf("app" to shade, "home" to home, "shade" to shade, "lock" to lock), line)

    /** What a request from a connection looks like to the phone: no tool facts, so the old rule offered it only Open. */
    private fun card(reach: ReachFacts?, loses: Boolean = false) =
        InboxCard(
            "val_1", CardKind.Approval, "Claude wants to run task_delete", "Approve to let it run once.", "", java.time.Instant.now().toString(),
            CardIcon.Info, null, false, "Allow", null, "", "pending", loses = loses, reach = reach,
        )

    private fun buttons(n: Notification) = n.actions.orEmpty().map { it.title.toString() }

    @Test fun reachParsesTheWordsAndIgnoresWhatItDoesNotKnow() {
        val parsed = ReachFacts.parse(JSONObject("""{"places":{"shade":"allow","home":"decline","wrist":"maybe"},"line":" Delete a task "}"""))
        assertNotNull(parsed)
        assertEquals("allow", parsed!!.at("shade"))
        assertEquals("decline", parsed.at("home"))
        // A word HQ did not send, or one this phone does not know, allows nothing.
        assertEquals("open", parsed.at("wrist"))
        assertEquals("open", parsed.at("lock"))
        assertEquals("Delete a task", parsed.line)
        assertNull(ReachFacts.parse(null))
        assertNull(ReachFacts.parse(JSONObject("""{"places":{}}""")))
    }

    @Test fun theShadeOffersWhatHqSaidItMayOffer() {
        assertEquals(listOf("Decline", "Allow once", "Open"), buttons(AlertPoster.build(c, card(reach("allow")), details = true, quiet = false)))
        assertEquals(listOf("Decline", "Open"), buttons(AlertPoster.build(c, card(reach("decline")), details = true, quiet = false)))
        assertEquals(listOf("Open"), buttons(AlertPoster.build(c, card(reach("open")), details = true, quiet = false)))
    }

    @Test fun aDeleteMayBeAllowedFromTheShadeWhenHqSaysItShowsWhole() {
        // The old rule never offered Allow for a request that loses something; HQ now says where it is safe, and the notice shows the whole line.
        val n = AlertPoster.build(c, card(reach("allow"), loses = true), details = true, quiet = false)
        assertTrue(buttons(n).contains("Allow once"))
        assertTrue(n.extras.getCharSequence(Notification.EXTRA_TEXT).toString().contains("task_delete"))
    }

    @Test fun anOlderHqKeepsTheOldRule() {
        assertEquals(listOf("Open"), buttons(AlertPoster.build(c, card(null, loses = true), details = true, quiet = false)))
    }

    @Test fun theLockScreenFollowsHqsWordToo() {
        val allowed = card(reach("open", lock = "allow")).copy(canAllow = true)
        assertTrue(AlertPoster.lockAllowed(c, allowed))
        assertFalse(AlertPoster.lockAllowed(c, card(reach("allow", lock = "open")).copy(canAllow = true)))
    }

    @Test fun theLauncherCardCarriesHqsWordAndTheWholeLine() {
        val raw = JSONObject(
            """{"id":"val_1","kind":"action_needed","title":"Claude wants to run task_delete","description":"x","state":"pending",
               "actions":["approve","reject"],"reach":{"places":{"app":"allow","home":"decline"},"line":"Delete a task"}}""",
        )
        val item = AlertPoster.itemOf(raw)
        assertNotNull(item.reach)
        val row = approvalItem(item)
        assertNotNull(row)
        assertEquals("decline", row!!.reach)
        assertEquals("Delete a task", row.summary)
        // An item HQ did not judge keeps Approve and Deny.
        assertNull(approvalItem(AlertPoster.itemOf(JSONObject(raw.toString()).apply { remove("reach") }))?.reach)
    }

    @Test fun anApprovalHqJudgedIsAnsweredFromTheCardByItsAppWord() {
        val item = AlertPoster.itemOf(JSONObject("""{"id":"val_2","kind":"action_needed","title":"Claude wants to run task_delete","description":"d","state":"pending","actions":["approve","reject"],"reach":{"places":{"app":"allow"},"line":"x"}}"""))
        assertTrue(InboxWords.card(item).canAllow)
    }
}
