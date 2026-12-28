package example.hq.spike

import android.app.KeyguardManager
import android.app.Notification
import android.app.NotificationManager
import android.content.Context
import androidx.test.core.app.ApplicationProvider
import example.hq.spike.ui.inbox.CardIcon
import example.hq.spike.ui.inbox.CardKind
import example.hq.spike.ui.inbox.InboxCard
import example.hq.spike.ui.inbox.InboxWords
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** What a notification says and which buttons it carries, for every case of rules 1 to 11 of wave-0/01-lock-screen.md. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class NoticePostingTest {
    private val c: Context = ApplicationProvider.getApplicationContext()
    private val nm get() = c.getSystemService(NotificationManager::class.java)

    @Before fun fresh() {
        // Details start on now; the cases below were written for the old start, so they say it out loud.
        c.getSharedPreferences("alerts", Context.MODE_PRIVATE).edit().clear().putBoolean("show_details", false).commit()
        AlertPoster.forgetPostingState()
        keyguard(secure = true, locked = false)
    }

    private fun keyguard(secure: Boolean, locked: Boolean) {
        val k = shadowOf(c.getSystemService(KeyguardManager::class.java))
        k.setIsDeviceSecure(secure)
        k.setKeyguardLocked(locked)
    }

    private fun card(kind: CardKind, id: String = "val_1", title: String, body: String, canAllow: Boolean = false, dialog: Boolean = false) =
        InboxCard(
            id, kind, title, body, "", "", CardIcon.Info, if (kind == CardKind.HelperAsks) "s-1" else null, canAllow, "Allow", null, "", "",
            loses = title.startsWith("Delete"), verb = "remove",
            excerpt = if (kind == CardKind.HelperAsks) listOf("Run this command?", "cargo build --release") else emptyList(),
        )

    private val helper get() = card(CardKind.HelperAsks, title = "Claude needs your OK", body = "Run this command?\ncargo build --release", canAllow = true)
    private val approval get() = card(CardKind.Approval, title = "Delete 3 old backups?", body = "The nightly backup wants to remove the 3 oldest copies.", canAllow = true)
    private val harmless get() = card(CardKind.Approval, title = "Publish the weekly note?", body = "It goes to your list at 09:00.", canAllow = true)

    private fun text(n: Notification) = listOf(Notification.EXTRA_TITLE, Notification.EXTRA_TEXT, Notification.EXTRA_BIG_TEXT).joinToString(" | ") { n.extras.getCharSequence(it)?.toString().orEmpty() }
    private fun buttons(n: Notification) = n.actions.orEmpty().map { it.title.toString() }

    @Test fun generalWordsNameWhoAndWhatKindOnly() {
        assertEquals(NoticeWords.Words("Claude needs your OK", "Open HQ to see what it wants to do."), NoticeWords.general(c, helper))
        assertEquals(NoticeWords.Words("A task needs your OK", "Open HQ to see what it wants to do."), NoticeWords.general(c, approval))
        assertEquals(NoticeWords.Words("A helper is stuck", "Open HQ to see which one."), NoticeWords.general(c, card(CardKind.HelperStuck, title = "Claude keeps hitting it", body = "x")))
        assertEquals(NoticeWords.Words("Your server HQ needs your OK", "Open HQ to see what it wants to do."), NoticeWords.general(c, card(CardKind.Approval, id = ServerHq.ID_PREFIX + "7", title = "Delete it", body = "b")))
        assertEquals(NoticeWords.Words("An update from HQ", "Tap to read it."), NoticeWords.general(c, card(CardKind.Update, title = "Board meeting notes", body = "Draft agenda saved to Notebooks/Work.")))
        assertEquals(NoticeWords.Words("HQ answered", "Tap to read."), NoticeWords.answered(c))
    }

    @Test fun aNewSignInInTheShadeIsNeverAllowedFromThereAndSaysWhatItIs() {
        val o = org.json.JSONObject("""{"id":"val_s","kind":"action_needed","title":"A new sign-in to your HQ","description":"x","state":"pending","metadata":{"sign_in":{"device_id":"dev-7"},"extra":{"source_task":"device_sign_in"}},"actions":["approve","reject"]}""")
        val card = InboxWords.card(AlertPoster.itemOf(o))
        assertEquals(CardKind.SignIn, card.kind)
        val n = AlertPoster.build(c, card, details = true, quiet = false)
        assertEquals(listOf("Open"), buttons(n))
        assertEquals("A new sign-in to your HQ", n.extras.getCharSequence(Notification.EXTRA_TITLE).toString())
    }

    @Test fun detailKeepsTheGeneralTitleAndNeverTheItemsOwn() {
        val d = NoticeWords.detail(c, approval)
        assertEquals("A task needs your OK", d.title)
        assertEquals("The nightly backup wants to remove the 3 oldest copies.", d.body)
        assertEquals("An update from HQ", NoticeWords.detail(c, card(CardKind.Update, title = "Board meeting notes", body = "Saved.")).title)
    }

    @Test fun noGeneralWordsShareFourWordsWithTheItem() {
        val fixtures = listOf(
            """{"id":"a1","kind":"action_needed","title":"Harness session 'claude in hq-oss' is waiting for you","description":"Session s-1 on mac-mini is blocked on a prompt or approval:\nDo you want to edit Chat.dc.html?\nRead it with x","state":"pending","metadata":{"extra":{"source_task":"session-supervisor"}},"actions":["approve","reject"]}""",
            """{"id":"a2","kind":"action_needed","title":"Delete 3 old backups?","description":"The nightly backup wants to remove the 3 oldest copies, from before Sep 21.","state":"pending","actions":["approve","reject"]}""",
            """{"id":"a3","kind":"value_item","title":"Backup finished","description":"2,860 notes saved to your Mac.","state":"pending","actions":["dismiss"]}""",
            """{"id":"a4","kind":"action_needed","title":"FR-12: Plan the quarterly review","description":"Ready for you to check the quarterly plan.","state":"pending","metadata":{"extra":{"source_task":"task_ready_for_review"}},"actions":[]}""",
        )
        for (json in fixtures) {
            val o = JSONObject(json)
            val shown = text(AlertPoster.build(c, InboxWords.card(AlertPoster.itemOf(o)), details = false, quiet = false))
            for (source in listOf(o.getString("title"), o.getString("description"))) assertFalse("$shown leaks $source", sharesRun(shown, source, 4))
        }
    }

    private fun sharesRun(shown: String, source: String, n: Int): Boolean {
        val s = source.lowercase().split(Regex("\\W+")).filter { it.isNotEmpty() }
        val hay = shown.lowercase().split(Regex("\\W+")).filter { it.isNotEmpty() }.joinToString(" ")
        return s.windowed(n).any { hay.contains(it.joinToString(" ")) }
    }

    @Test fun detailsAreOnUnlessTheOwnerTurnedThemOff() {
        c.getSharedPreferences("alerts", Context.MODE_PRIVATE).edit().clear().commit()
        assertTrue(AlertPoster.showDetails(c))
        // Still only while the phone is unlocked and has a secure lock.
        assertTrue(AlertPoster.detailsNow(c))
        keyguard(secure = true, locked = true)
        assertFalse(AlertPoster.detailsNow(c))
        keyguard(secure = false, locked = false)
        assertFalse(AlertPoster.detailsNow(c))
        AlertPoster.setShowDetails(c, false)
        assertFalse(AlertPoster.showDetails(c))
    }

    @Test fun detailsAreOffWhenTheOwnerStoredThat() {
        assertFalse(AlertPoster.showDetails(c))
        c.getSharedPreferences("alerts", Context.MODE_PRIVATE).edit().putBoolean("allow_answers", true).commit()
        assertFalse(AlertPoster.showDetails(c))
        AlertPoster.setShowDetails(c, true)
        assertTrue(AlertPoster.showDetails(c))
    }

    @Test fun detailsNeedTheSwitchASecureLockAndAnUnlockedPhone() {
        assertFalse(AlertPoster.detailsNow(c))
        AlertPoster.setShowDetails(c, true)
        assertTrue(AlertPoster.detailsNow(c))
        keyguard(secure = true, locked = true)
        assertFalse(AlertPoster.detailsNow(c))
        keyguard(secure = false, locked = false)
        assertFalse(AlertPoster.detailsNow(c))
    }

    @Test fun detailsOffGiveGeneralWordsAndOpenOnly() {
        val n = AlertPoster.build(c, helper, details = false, quiet = false)
        assertEquals("Claude needs your OK | Open HQ to see what it wants to do. | Open HQ to see what it wants to do.", text(n))
        assertEquals(listOf("Open"), buttons(n))
    }

    @Test fun detailsOnAndUnlockedGiveDeclineAllowOnceOpenInThatOrder() {
        val n = AlertPoster.build(c, helper, details = true, quiet = false)
        assertTrue(text(n).contains("cargo build --release"))
        assertEquals(listOf("Decline", "Allow once", "Open"), buttons(n))
        assertTrue(n.actions[1].isAuthenticationRequired)
        assertFalse(n.actions[0].isAuthenticationRequired)
    }

    @Test fun aLosingRequestShowsDetailsButKeepsOpenOnly() {
        val n = AlertPoster.build(c, approval, details = true, quiet = false)
        assertTrue(text(n).contains("3 oldest copies"))
        assertEquals(listOf("Open"), buttons(n))
        assertEquals(listOf("Decline", "Allow once", "Open"), buttons(AlertPoster.build(c, harmless, details = true, quiet = false)))
    }

    @Test fun aLosingRequestNeverGetsAllowWithDetailsOff() {
        assertEquals(listOf("Open"), buttons(AlertPoster.build(c, approval, details = false, quiet = false)))
    }

    @Test fun aStuckHelperAndAnUpdateHaveNoAnswerButtons() {
        assertEquals(listOf("Open"), buttons(AlertPoster.build(c, card(CardKind.HelperStuck, title = "t", body = "b"), details = true, quiet = false)))
        assertTrue(AlertPoster.build(c, card(CardKind.Update, title = "t", body = "b"), details = true, quiet = false).actions.isNullOrEmpty())
    }

    @Test @Config(sdk = [30]) fun beforeAndroid12DetailsShowWithOpenOnly() {
        val n = AlertPoster.build(c, helper, details = true, quiet = false)
        assertTrue(text(n).contains("cargo build --release"))
        assertEquals(listOf("Open"), buttons(n))
    }

    @Test fun aHelperQuestionWithADialogOffersDeclineAlways() {
        val withDialog = helper.copy(canAllow = false, dialog = example.hq.spike.data.HqClient.AlertDialog("s-1", 1L, "command", "Run it?", "cargo build", null, false))
        assertEquals(listOf("Decline", "Open"), buttons(AlertPoster.build(c, withDialog, details = true, quiet = false)))
    }

    @Test fun everyNoticeCarriesAPublicVersionAndPrivateVisibility() {
        val needs = AlertPoster.build(c, helper, details = false, quiet = false)
        assertEquals(Notification.VISIBILITY_PRIVATE, needs.visibility)
        assertEquals("Something needs you | Unlock to see what. | ", text(needs.publicVersion).replace(" | $", " | "))
        val update = AlertPoster.build(c, card(CardKind.Update, title = "t", body = "b"), details = false, quiet = false)
        assertEquals("1 new update", update.publicVersion.extras.getCharSequence(Notification.EXTRA_TITLE).toString())
        assertEquals("Unlock to read it.", update.publicVersion.extras.getCharSequence(Notification.EXTRA_TEXT).toString())
    }

    @Test fun theSimpleNoticesKeepThePublicVersionToo() {
        AlertPoster.post(c, mapOf("v1" to item("v1", "Delete 3 old backups?")), listOf("v1", "v2", "v3"), 1)
        val folded = shadowOf(nm).allNotifications.first { text(it).startsWith("2 more waiting for you") }
        assertEquals("Open HQ to see them.", folded.extras.getCharSequence(Notification.EXTRA_TEXT).toString())
        assertNotNull(folded.publicVersion)
        assertEquals(Notification.VISIBILITY_PRIVATE, folded.visibility)
    }

    @Test fun newerUpdatesNeverPushAnAskOutOfItsOwnNotice() {
        fun update(n: Int) = JSONObject("""{"id":"u$n","kind":"value_item","title":"Backup $n finished","description":"Saved.","state":"pending","actions":["dismiss"]}""")
        // HQ lists newest first, so the ask that has waited longest comes last.
        val items = (1..6).associate { "u$it" to update(it) } + ("v1" to item("v1", "Delete 3 old backups?"))
        val own = AlertPoster.post(c, items, items.keys.toList(), 5)
        assertTrue("v1" in own)
        assertNotNull(shadowOf(nm).getNotification(AlertPoster.notificationId("v1")))
        assertFalse(shadowOf(nm).allNotifications.any { "more waiting for you" in text(it) })
        // Three updates have their own notice this hour; the other three, shown or not, are one line.
        assertTrue(shadowOf(nm).allNotifications.any { text(it).startsWith("3 updates from HQ") })
    }

    private fun item(id: String, title: String) = JSONObject(
        """{"id":"$id","kind":"action_needed","title":"$title","description":"The nightly backup wants to remove the 3 oldest copies.","state":"pending","actions":["approve","reject"]}""",
    )

    @Test fun theServerSignOutNamesNoAddress() {
        AlertPoster.serverSignedOut(c)
        val n = shadowOf(nm).allNotifications.single()
        assertEquals("Your server HQ signed this phone out | Its questions stop arriving here. Sign in again in Settings. | Its questions stop arriving here. Sign in again in Settings.", text(n))
        assertFalse(text(n).contains("hq.example.ts.net"))
        assertNotNull(n.publicVersion)
        assertFalse(text(n.publicVersion).contains("hq.example.ts.net"))
    }

    @Test fun lockingPostsTheGeneralWordsOverADetailedNotice() {
        AlertPoster.setShowDetails(c, true)
        val items = mapOf("v1" to item("v1", "Publish the weekly note?"))
        AlertPoster.post(c, items, listOf("v1"), 5)
        assertTrue(text(shadowOf(nm).allNotifications.single()).contains("3 oldest copies"))
        AlertPoster.repost(c, items, forceGeneral = true)
        val locked = shadowOf(nm).allNotifications.single()
        assertFalse(text(locked).contains("3 oldest copies"))
        assertEquals(listOf("Open"), buttons(locked))
        assertTrue(locked.flags and Notification.FLAG_ONLY_ALERT_ONCE != 0)
        AlertPoster.repost(c, items, forceGeneral = false)
        val back = shadowOf(nm).allNotifications.single()
        assertTrue(text(back).contains("3 oldest copies"))
        assertTrue(back.flags and Notification.FLAG_ONLY_ALERT_ONCE != 0)
    }

    @Test fun aNoticePostedWhileLockedIsGeneralFromTheStart() {
        AlertPoster.setShowDetails(c, true)
        keyguard(secure = true, locked = true)
        AlertPoster.post(c, mapOf("v1" to item("v1", "Publish the weekly note?")), listOf("v1"), 5)
        assertFalse(text(shadowOf(nm).allNotifications.single()).contains("3 oldest copies"))
    }

    @Test fun turningDetailsOffTakesThemOffTheShadeAtOnce() {
        AlertPoster.setShowDetails(c, true)
        val items = mapOf("v1" to item("v1", "Publish the weekly note?"))
        AlertPoster.post(c, items, listOf("v1"), 5)
        Alerts.track(items)
        AlertPoster.setShowDetails(c, false)
        assertFalse(text(shadowOf(nm).allNotifications.single()).contains("3 oldest copies"))
    }

    @Test fun withNoSecureLockDetailsNeverPost() {
        AlertPoster.setShowDetails(c, true)
        keyguard(secure = false, locked = false)
        AlertPoster.post(c, mapOf("v1" to item("v1", "Publish the weekly note?")), listOf("v1"), 5)
        val n = shadowOf(nm).allNotifications.single()
        assertFalse(text(n).contains("3 oldest copies"))
        assertEquals(listOf("Open"), buttons(n))
    }

    @Test fun theChannelsAreMadeOnceWithTheBoardsImportance() {
        val ch = AlertPoster.channels(c).associateBy { it.id }
        assertEquals(listOf("needs", "replies", "updates", "app_updates", "app_updates_back", "downloads", "edge_progress", "watches", "hub_min"), AlertPoster.channels(c).map { it.id })
        assertEquals(NotificationManager.IMPORTANCE_HIGH, ch.getValue("needs").importance)
        assertEquals(NotificationManager.IMPORTANCE_DEFAULT, ch.getValue("updates").importance)
        assertEquals(null, ch.getValue("updates").sound)
        assertEquals(NotificationManager.IMPORTANCE_LOW, ch.getValue("app_updates").importance)
        assertEquals(NotificationManager.IMPORTANCE_HIGH, ch.getValue("app_updates_back").importance)
        assertEquals(null, ch.getValue("app_updates_back").sound)
        assertEquals(NotificationManager.IMPORTANCE_LOW, ch.getValue("downloads").importance)
        assertEquals(NotificationManager.IMPORTANCE_MIN, ch.getValue("hub_min").importance)
        assertEquals("HQ is running", ch.getValue("hub_min").name.toString())
    }

    @Test fun anUpgraderStartsWithDetailsOffAndSeesTheNoteOnce() {
        c.getSharedPreferences("alerts", Context.MODE_PRIVATE).edit().putString("seen", "a\nb").putBoolean("allow_answers", true).commit()
        AlertPoster.migrate(c)
        assertFalse(AlertPoster.showDetails(c))
        assertFalse(c.getSharedPreferences("alerts", Context.MODE_PRIVATE).contains("allow_answers"))
        assertTrue(AlertPoster.upgraderNote(c))
        AlertPoster.clearUpgraderNote(c)
        assertFalse(AlertPoster.upgraderNote(c))
    }

    @Test fun aFreshInstallGetsNoUpgraderNote() {
        AlertPoster.migrate(c)
        assertFalse(AlertPoster.upgraderNote(c))
    }

    @Test fun aFailedAnswerReadsTheCatalogueWordsNotTheRetiredOnes() {
        assertEquals("Couldn't send your answer.", c.getString(R.string.fail_send_answer_title))
        assertEquals("HQ didn't answer in time. Try again.", c.getString(R.string.fail_send_answer_no_reply_body))
        assertFalse(c.getString(R.string.fail_send_answer_no_reply_body).contains("didn't reply"))
    }

    private val named get() = approval.copy(notice = example.hq.spike.data.NoticeFacts("Merge pull requests", "R2", "Merge pull requests. High risk, open on phone.", false))

    @Test fun aNamedAskSaysItsKindAndRiskInsteadOfOpenHq() {
        val w = NoticeWords.general(c, named)
        assertEquals(NoticeWords.Words("Merge pull requests", "Needs your OK \u00b7 High risk"), w)
        assertFalse(w.body.contains("Open HQ"))
        // The label is the whole of what it says: nothing from the request's own words.
        assertFalse((w.title + w.body).contains("backups"))
        assertEquals("Needs your OK \u00b7 Low risk", NoticeWords.general(c, named.copy(notice = named.notice!!.copy(tier = "R0"))).body)
        assertEquals("Needs your OK \u00b7 Security change", NoticeWords.general(c, named.copy(notice = named.notice!!.copy(tier = "R3"))).body)
    }

    @Test fun anAskFromAnOlderHqKeepsTheOldWords() {
        assertEquals("Open HQ to see what it wants to do.", NoticeWords.general(c, approval).body)
    }

    @Test fun aGeneralNoticeSaysWhyUnderItsWords() {
        // Details off: the reason is the switch.
        val off = AlertPoster.build(c, named, details = false, quiet = false)
        assertEquals("Details off", off.extras.getCharSequence(Notification.EXTRA_SUB_TEXT)?.toString())
        // Details on and the phone unlocked: the notice has its details, so no reason is needed.
        AlertPoster.setShowDetails(c, true)
        val detailed = AlertPoster.build(c, named, details = true, quiet = false)
        assertEquals(null, detailed.extras.getCharSequence(Notification.EXTRA_SUB_TEXT))
        // Details on, but the notice went out locked.
        val locked = AlertPoster.build(c, named, details = false, quiet = false)
        assertEquals("Phone was locked", locked.extras.getCharSequence(Notification.EXTRA_SUB_TEXT)?.toString())
        keyguard(secure = false, locked = false)
        assertEquals("No screen lock", AlertPoster.build(c, named, details = false, quiet = false).extras.getCharSequence(Notification.EXTRA_SUB_TEXT)?.toString())
    }

    @Test fun theReasonIsTheFirstThatApplies() {
        assertEquals(NoticeWords.Why.DetailsOff, NoticeWords.why(showDetails = false, secure = false))
        assertEquals(NoticeWords.Why.NoLock, NoticeWords.why(showDetails = true, secure = false))
        assertEquals(NoticeWords.Why.Locked, NoticeWords.why(showDetails = true, secure = true))
    }

    @Test fun aReminderGetsNoReasonLine() {
        val reminder = card(CardKind.Reminder, title = "Call Sam", body = "at 5")
        assertEquals(null, AlertPoster.build(c, reminder, details = false, quiet = false).extras.getCharSequence(Notification.EXTRA_SUB_TEXT))
    }

    @Test fun theTestNoticeShowsBothWordingsAndItsButtonsSendNothing() {
        AlertPoster.postTest(c)
        val general = shadowOf(nm).getNotification(AlertPoster.notificationId(AlertPoster.TEST_GENERAL))
        val detailed = shadowOf(nm).getNotification(AlertPoster.notificationId(AlertPoster.TEST_DETAIL))
        assertEquals("Test ask", general.extras.getCharSequence(Notification.EXTRA_TITLE).toString())
        assertEquals("Needs your OK \u00b7 Medium risk", general.extras.getCharSequence(Notification.EXTRA_TEXT).toString())
        assertEquals(listOf("Open"), buttons(general))
        assertEquals("This is a test. Nothing is waiting on you.", detailed.extras.getCharSequence(Notification.EXTRA_TEXT).toString())
        assertEquals(listOf("Decline", "Allow once", "Open"), buttons(detailed))
        assertTrue(AlertPoster.isTest(AlertPoster.TEST_DETAIL))
        assertFalse(AlertPoster.isTest("val_1"))
        AlertPoster.testAnswered(c, AlertPoster.TEST_DETAIL, "approve")
        val after = shadowOf(nm).getNotification(AlertPoster.notificationId(AlertPoster.TEST_DETAIL))
        assertEquals("Test notice answered", after.extras.getCharSequence(Notification.EXTRA_TITLE).toString())
        assertEquals("You tapped Allow once. Nothing was sent to HQ.", after.extras.getCharSequence(Notification.EXTRA_TEXT).toString())
    }

    private fun facts(tier: String, approve: Boolean, line: String = "Merge pull requests. High risk, open on phone.") = example.hq.spike.data.NoticeFacts("Merge pull requests", tier, line, approve)
    private fun stamp() = java.time.Instant.now().toString()
    private val smallAsk get() = approval.copy(notice = facts("R1", true, "Add a calendar event. Medium risk."), loses = false, createdAt = stamp())
    private val bigAsk get() = approval.copy(notice = facts("R2", false), loses = false, createdAt = stamp())

    @Test fun aWristLineIsPlainAsciiAndShortWhateverHqSent() {
        assertEquals("Run a command High risk", NoticeWords.wristSafe("Run a command \u2014 High risk \ud83d\ude80"))
        assertEquals(null, NoticeWords.wristSafe("\ud83d\ude80 \u2014"))
        val cut = NoticeWords.wristSafe("word ".repeat(40))!!
        assertTrue(cut.length <= NoticeWords.WRIST_MAX)
        assertTrue(cut.endsWith("..."))
        assertTrue(cut.all { it.code in 32..126 })
    }

    @Test fun withTheWatchOffTheGeneralWordsStay() {
        keyguard(secure = true, locked = true)
        val n = AlertPoster.build(c, smallAsk, details = false, quiet = false)
        assertEquals("Needs your OK \u00b7 Medium risk", n.extras.getCharSequence(Notification.EXTRA_TEXT).toString())
        assertEquals(listOf("Open"), buttons(n))
    }

    @Test fun withTheWatchOnALockedPhonePostsTheWristLineAndKeepsTheLockScreenGeneral() {
        AlertPoster.setWristMode(c, true)
        keyguard(secure = true, locked = true)
        val n = AlertPoster.build(c, smallAsk, details = false, quiet = false)
        assertEquals("HQ needs your OK", n.extras.getCharSequence(Notification.EXTRA_TITLE).toString())
        assertEquals("Add a calendar event. Medium risk.", n.extras.getCharSequence(Notification.EXTRA_TEXT).toString())
        assertEquals(null, n.extras.getCharSequence(Notification.EXTRA_SUB_TEXT))
        assertEquals(Notification.VISIBILITY_PRIVATE, n.visibility)
        assertEquals("Something needs you", n.publicVersion.extras.getCharSequence(Notification.EXTRA_TITLE).toString())
    }

    @Test fun aSmallAskCanBeAllowedFromTheWristWithoutUnlockingAndABigOneCannot() {
        AlertPoster.setWristMode(c, true)
        keyguard(secure = true, locked = true)
        val small = AlertPoster.build(c, smallAsk, details = false, quiet = false)
        assertEquals(listOf("Decline", "Allow once", "Open"), buttons(small))
        assertFalse(small.actions.first { it.title.toString() == "Allow once" }.isAuthenticationRequired)
        val big = AlertPoster.build(c, bigAsk, details = false, quiet = false)
        assertEquals(listOf("Decline", "Open"), buttons(big))
    }

    @Test fun aLosingOrOldAskIsNeverOfferedAllowOnTheWrist() {
        AlertPoster.setWristMode(c, true)
        keyguard(secure = true, locked = true)
        assertEquals(listOf("Decline", "Open"), buttons(AlertPoster.build(c, smallAsk.copy(loses = true), details = false, quiet = false)))
        val old = java.time.Instant.now().minusSeconds(11 * 60).toString()
        assertEquals(listOf("Decline", "Open"), buttons(AlertPoster.build(c, smallAsk.copy(createdAt = old), details = false, quiet = false)))
    }

    @Test fun aWristNoticeWithNoLineFromAnOlderHqFallsBackToTheGeneralWords() {
        AlertPoster.setWristMode(c, true)
        assertEquals("Open HQ to see what it wants to do.", NoticeWords.general(c, approval).body)
        val n = AlertPoster.build(c, approval, details = false, quiet = false)
        assertEquals("Open HQ to see what it wants to do.", n.extras.getCharSequence(Notification.EXTRA_TEXT).toString())
    }

    @Test fun anAskIsYoungForTheWristForTenMinutes() {
        val now = java.time.Instant.parse("2026-12-18T12:00:00Z")
        assertTrue(AlertPoster.wristFresh("2026-12-18T11:55:00.123456Z", now))
        assertFalse(AlertPoster.wristFresh("2026-12-18T11:49:00Z", now))
        assertFalse(AlertPoster.wristFresh("yesterday", now))
        assertFalse(AlertPoster.wristFresh(null, now))
    }

    @Test fun aReplyNoticeIsReadableOnTheLockScreenByDefault() {
        keyguard(secure = true, locked = true)
        assertTrue(AlertPoster.showReplyText(c))
        val n = AlertPoster.replyNotice(c, AlertPoster.UPDATES, "HQ answered", "I moved the meeting to Friday.", "I moved the meeting to Friday.\nNothing else changed.", AlertPoster.open(c))
        assertEquals(Notification.VISIBILITY_PUBLIC, n.visibility)
        assertEquals(Notification.CATEGORY_MESSAGE, n.category)
        assertEquals("I moved the meeting to Friday.", n.extras.getCharSequence(Notification.EXTRA_TEXT).toString())
        assertTrue(n.extras.getCharSequence(Notification.EXTRA_BIG_TEXT).toString().contains("Nothing else changed."))
    }

    @Test fun theReplyWordsSwitchStartsOnAndCanBeTurnedOff() {
        assertTrue(AlertPoster.showReplyText(c))
        AlertPoster.setShowReplyText(c, false)
        assertFalse(AlertPoster.showReplyText(c))
        // The general notice stays private whatever this says: approvals have their own switch.
        val general = AlertPoster.simpleNotice(c, AlertPoster.UPDATES, "HQ answered", "Tap to read.", AlertPoster.open(c))
        assertEquals(Notification.VISIBILITY_PRIVATE, general.visibility)
    }
    private fun askItem(id: String, created: String = stamp()) = JSONObject(
        """{"id":"$id","kind":"action_needed","title":"Merge the weekly branch?","description":"HQ wants to merge.","state":"pending","created_at":"$created",
        "actions":["approve","reject"],"notice_words":{"label":"Add a calendar event","tier":"R1","wrist":{"line":"Add a calendar event. Medium risk.","approve":true}}}""",
    )

    private fun shown() = shadowOf(nm).allNotifications

    @Test fun aBurstOfWristAsksMakesThreeNoticesAndOneFoldedLine() {
        AlertPoster.setWristMode(c, true)
        keyguard(secure = true, locked = true)
        val ids = (1..5).map { "a$it" }
        AlertPoster.post(c, ids.associateWith { askItem(it) }, ids, 5)
        val texts = shown().map { text(it) }
        assertEquals(3, texts.count { it.contains("Add a calendar event. Medium risk.") })
        assertEquals(1, texts.count { it.startsWith("2 more waiting for you") })
    }

    @Test fun theWristHourHoldsSixOwnNoticesAndTheRestFold() {
        AlertPoster.setWristMode(c, true)
        keyguard(secure = true, locked = true)
        for (round in 0 until 2) {
            val ids = (1..3).map { "r$round$it" }
            AlertPoster.post(c, ids.associateWith { askItem(it) }, ids, 5)
        }
        assertEquals(0, AlertPoster.wristLeft(c))
        AlertPoster.post(c, mapOf("late" to askItem("late")), listOf("late"), 5)
        val texts = shown().map { text(it) }
        assertEquals(6, texts.count { it.contains("Add a calendar event. Medium risk.") })
        assertTrue(texts.any { it.startsWith("1 more waiting for you") })
        // An hour later the room is back.
        assertEquals(AlertPoster.WRIST_PER_HOUR, AlertPoster.wristLeft(c, System.currentTimeMillis() + 3_700_000L))
    }

    @Test fun withTheWatchOffNothingCountsAgainstTheWristHour() {
        // A locked burst is one "N waiting" notice by default; this case is about each ask having its own notice.
        AlertPoster.setLockAnswers(c, false)
        keyguard(secure = true, locked = true)
        val ids = (1..5).map { "g$it" }
        AlertPoster.post(c, ids.associateWith { askItem(it) }, ids, 5)
        assertEquals(5, shown().size)
        assertEquals(AlertPoster.WRIST_PER_HOUR, AlertPoster.wristLeft(c))
    }

    @Test fun anAskThatArrivedGeneralIsPostedAgainUnderANewIdOnceWhenDetailsCanShow() {
        AlertPoster.setShowDetails(c, true)
        keyguard(secure = true, locked = true)
        val items = mapOf("v1" to askItem("v1"))
        AlertPoster.post(c, items, listOf("v1"), 5)
        val before = AlertPoster.notificationId("v1")
        assertFalse(text(shown().single()).contains("HQ wants to merge"))
        keyguard(secure = true, locked = false)
        AlertPoster.repost(c, items, forceGeneral = false)
        val upgraded = shown().single()
        assertTrue(text(upgraded).contains("HQ wants to merge"))
        assertEquals(0, upgraded.flags and Notification.FLAG_ONLY_ALERT_ONCE)
        assertTrue(AlertPoster.notificationId("v1") != before)
        // The next change is quiet and keeps the new id.
        AlertPoster.repost(c, items, forceGeneral = true)
        val quiet = shown().single()
        assertTrue(quiet.flags and Notification.FLAG_ONLY_ALERT_ONCE != 0)
        // When the ask is gone, the notice under the new id goes too.
        AlertPoster.cancelGone(c, listOf("v1"), emptySet())
        assertEquals(0, shown().size)
    }

    @Test fun turningTheWatchOnPostsAGeneralAskAgainWithItsLine() {
        keyguard(secure = true, locked = true)
        val items = mapOf("v1" to askItem("v1"))
        AlertPoster.post(c, items, listOf("v1"), 5)
        AlertPoster.setWristMode(c, true)
        AlertPoster.repost(c, items, forceGeneral = false)
        val n = shown().single()
        assertTrue(text(n).contains("Add a calendar event. Medium risk."))
        assertEquals(0, n.flags and Notification.FLAG_ONLY_ALERT_ONCE)
    }

    @Test fun anOldGeneralAskOrOneThatArrivedDetailedGetsQuietUpdatesOnly() {
        AlertPoster.setShowDetails(c, true)
        keyguard(secure = true, locked = true)
        val old = java.time.Instant.now().minusSeconds(3600).toString()
        val items = mapOf("old" to askItem("old", old))
        AlertPoster.post(c, items, listOf("old"), 5)
        keyguard(secure = true, locked = false)
        AlertPoster.repost(c, items, forceGeneral = false)
        assertTrue(shown().single().flags and Notification.FLAG_ONLY_ALERT_ONCE != 0)
        // Detailed at arrival, then locked and unlocked: the watch already had the words, so nothing buzzes again.
        val fresh = mapOf("v2" to askItem("v2"))
        AlertPoster.post(c, fresh, listOf("v2"), 5)
        AlertPoster.repost(c, fresh, forceGeneral = true)
        AlertPoster.repost(c, fresh, forceGeneral = false)
        assertTrue(shadowOf(nm).getNotification(AlertPoster.notificationId("v2")).flags and Notification.FLAG_ONLY_ALERT_ONCE != 0)
    }

    @Test fun theLineForTheRestGoesWhenTheLastQuestionInEveryListIsAnswered() {
        fun shown() = nm.activeNotifications.map { it.id }
        val note = Notification.Builder(c, AlertPoster.NEEDS).setSmallIcon(android.R.drawable.stat_notify_sync).build()
        nm.notify(NoticeIds.NEEDS_FOLDED, note)
        nm.notify(NoticeIds.LOCK_BATCH, note)
        AlertPoster.waitingNow(c, "phone", 7, lists = 2)
        AlertPoster.waitingNow(c, "phone", 0, lists = 2)
        assertEquals("the server's list has not been read yet", listOf(NoticeIds.LOCK_BATCH, NoticeIds.NEEDS_FOLDED), shown().sorted())
        AlertPoster.waitingNow(c, "server", 1, lists = 2)
        assertEquals("one still waits there", 2, shown().size)
        AlertPoster.waitingNow(c, "server", 0, lists = 2)
        assertEquals(emptyList<Int>(), shown())
    }

    @Test fun whatAllowLowRiskDidStaysOnTheShadeForItsFewSeconds() {
        nm.notify(NoticeIds.LOCK_BATCH, Notification.Builder(c, AlertPoster.NEEDS).setSmallIcon(android.R.drawable.stat_notify_sync).build())
        AlertPoster.waitingNow(c, "phone", 3, lists = 1)
        AlertPoster.answeredNow(AnswerReceiver.BATCH)
        AlertPoster.waitingNow(c, "phone", 0, lists = 1)
        assertEquals(listOf(NoticeIds.LOCK_BATCH), nm.activeNotifications.map { it.id })
    }

    @Test fun noTwoNoticesShareANumber() {
        assertEquals(NoticeIds.all.size, NoticeIds.all.toSet().size)
        assertTrue(NoticeIds.all.all { it in 2 until NoticeIds.FIRST_HASHED })
    }
}
