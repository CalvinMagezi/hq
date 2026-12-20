package example.hq.spike

import android.app.KeyguardManager
import android.app.Notification
import android.app.NotificationManager
import android.content.Context
import androidx.test.core.app.ApplicationProvider
import example.hq.spike.data.NoticeFacts
import example.hq.spike.ui.inbox.CardIcon
import example.hq.spike.ui.inbox.CardKind
import example.hq.spike.ui.inbox.InboxCard
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** Answering from a locked phone (WA6): which asks get buttons there, what they say, and the one "N waiting" notice. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class LockScreenAnswersTest {
    private val c: Context = ApplicationProvider.getApplicationContext()
    private val nm get() = c.getSystemService(NotificationManager::class.java)

    @Before fun fresh() {
        c.getSharedPreferences("alerts", Context.MODE_PRIVATE).edit().clear().commit()
        AlertPoster.forgetPostingState()
        keyguard(secure = true, locked = true)
    }

    private fun keyguard(secure: Boolean, locked: Boolean) {
        val k = shadowOf(c.getSystemService(KeyguardManager::class.java))
        k.setIsDeviceSecure(secure)
        k.setKeyguardLocked(locked)
    }

    private fun facts(tier: String = "R1", lock: Boolean = true) =
        NoticeFacts("Save a commit", tier, "Save a commit. Medium risk.", wristApprove = tier == "R0" || tier == "R1", batch = lock, lockAllow = lock)

    /** A plain tool approval that HQ called low risk and that was raised just now. */
    private fun approval(id: String = "val_1", tier: String = "R1", lock: Boolean = true) =
        InboxCard(
            id, CardKind.Approval, "Save a commit", "Saves the commit.", "", java.time.Instant.now().toString(), CardIcon.Info, null, true, "Allow", null, "", "pending",
            notice = facts(tier, lock),
        )

    private fun buttons(n: Notification) = n.actions.orEmpty().map { it.title.toString() }
    private fun text(n: Notification) = listOf(Notification.EXTRA_TITLE, Notification.EXTRA_TEXT).joinToString(" | ") { n.extras.getCharSequence(it)?.toString().orEmpty() }

    @Test fun aLowRiskApprovalGetsDeclineAndAllowOnceOnALockedPhoneWithOnlyItsKindAndRisk() {
        val n = AlertPoster.build(c, approval(), details = false, quiet = false)
        assertEquals(listOf("Decline", "Allow once", "Open"), buttons(n))
        assertEquals(Notification.VISIBILITY_PUBLIC, n.visibility)
        assertEquals("Save a commit | Needs your OK \u00b7 Medium risk", text(n))
        assertFalse(text(n).contains("Saves the commit"))
    }

    @Test fun nothingHqDidNotCallLowRiskGetsAButtonOnALockedPhone() {
        for (card in listOf(
            approval(tier = "R2", lock = false),
            approval(tier = "R3", lock = false),
            approval().copy(loses = true),
            approval().copy(tainted = true),
            approval().copy(readFirst = "long_request"),
            approval().copy(canAllow = false),
            approval().copy(notice = null),
        )) {
            val n = AlertPoster.build(c, card, details = false, quiet = false)
            assertEquals(listOf("Open"), buttons(n))
            assertEquals(Notification.VISIBILITY_PRIVATE, n.visibility)
        }
    }

    @Test fun anOldAskNeedsALookAtThePhone() {
        val old = approval().copy(createdAt = java.time.Instant.now().minusSeconds(11 * 60).toString())
        assertFalse(AlertPoster.lockAllowed(c, old))
        assertEquals(listOf("Open"), buttons(AlertPoster.build(c, old, details = false, quiet = false)))
        assertTrue(AlertPoster.lockAllowed(c, approval()))
    }

    @Test fun theSwitchAndASecureLockBothMatter() {
        AlertPoster.setLockAnswers(c, false)
        assertFalse(AlertPoster.lockAllowed(c, approval()))
        assertEquals(listOf("Open"), buttons(AlertPoster.build(c, approval(), details = false, quiet = false)))
        AlertPoster.setLockAnswers(c, true)
        keyguard(secure = false, locked = true)
        assertFalse(AlertPoster.lockAllowed(c, approval()))
    }

    @Test fun theSwitchStartsOn() {
        assertTrue(AlertPoster.lockAnswers(c))
        assertTrue(AlertPoster.showDetails(c))
    }

    @Test fun aSecurityChangeIsOpenedNotAllowedFromTheShade() {
        keyguard(secure = true, locked = false)
        val r3 = approval(tier = "R3", lock = false)
        assertEquals(listOf("Open"), buttons(AlertPoster.build(c, r3, details = true, quiet = false)))
        // A medium ask keeps Decline and Allow once while unlocked, as before.
        assertEquals(listOf("Decline", "Allow once", "Open"), buttons(AlertPoster.build(c, approval(tier = "R2", lock = false), details = true, quiet = false)))
    }

    private fun raw(id: String) = JSONObject(
        """{"id":"$id","kind":"action_needed","title":"HQ wants to run a tool","description":"Approve to let it run once.","state":"pending","actions":["approve","reject"]}""",
    )

    @Test fun threeAsksArrivingWhileLockedMakeOneNoticeWithACount() {
        val items = (1..3).associate { "v$it" to raw("v$it") }
        val own = AlertPoster.post(c, items, items.keys.toList(), 5)
        assertEquals(emptyList<String>(), own)
        val n = shadowOf(nm).allNotifications.single()
        assertEquals("3 waiting for you | Open HQ to see them.", text(n))
        assertEquals(Notification.VISIBILITY_PUBLIC, n.visibility)
        // Nothing here is known to be low risk, so there is no Allow low risk.
        assertEquals(listOf("Open"), buttons(n))
    }

    @Test fun twoAsksStayTwoNoticesAndAnUnlockedPhoneNeverBatches() {
        val two = (1..2).associate { "v$it" to raw("v$it") }
        AlertPoster.post(c, two, two.keys.toList(), 5)
        assertEquals(2, shadowOf(nm).allNotifications.size)
        nm.cancelAll()
        keyguard(secure = true, locked = false)
        val three = (1..3).associate { "w$it" to raw("w$it") }
        AlertPoster.post(c, three, three.keys.toList(), 5)
        assertEquals(3, shadowOf(nm).allNotifications.size)
    }

    @Test fun aBurstForAWatchKeepsItsOwnFoldInsteadOfTheSummary() {
        AlertPoster.setWristMode(c, true)
        val items = (1..3).associate { "v$it" to raw("v$it") }
        AlertPoster.post(c, items, items.keys.toList(), 5)
        assertTrue(shadowOf(nm).allNotifications.none { text(it).startsWith("3 waiting for you") })
    }

    @Test fun withTheSwitchOffABurstIsStillOneNoticeEach() {
        AlertPoster.setLockAnswers(c, false)
        val items = (1..3).associate { "v$it" to raw("v$it") }
        AlertPoster.post(c, items, items.keys.toList(), 5)
        assertEquals(3, shadowOf(nm).allNotifications.size)
    }

    @Test fun theSummaryOffersAllowLowRiskOnlyWhenEveryAskQualifies() {
        val cards = (1..3).map { approval(id = "val_$it") }
        val platform = nm
        AlertPoster.postLockSummary(c, platform, cards)
        val n = shadowOf(nm).allNotifications.single()
        assertEquals("3 waiting for you | All low risk. You can allow them together.", text(n))
        assertEquals(listOf("Allow low risk", "Open"), buttons(n))
        nm.cancelAll()
        AlertPoster.postLockSummary(c, platform, cards + approval(id = "val_9", tier = "R2", lock = false))
        assertEquals(listOf("Open"), buttons(shadowOf(nm).allNotifications.single()))
    }

    @Test fun unlockingTakesTheSummaryAway() {
        AlertPoster.postLockSummary(c, nm, (1..3).map { approval(id = "val_$it") })
        assertEquals(1, shadowOf(nm).allNotifications.size)
        keyguard(secure = true, locked = false)
        AlertPoster.repost(c, emptyMap(), forceGeneral = false)
        assertEquals(0, shadowOf(nm).allNotifications.size)
    }
}
