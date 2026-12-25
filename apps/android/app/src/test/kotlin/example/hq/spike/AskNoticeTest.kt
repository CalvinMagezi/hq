package example.hq.spike

import android.app.Notification
import android.content.Context
import androidx.test.core.app.ApplicationProvider
import example.hq.spike.ui.inbox.CardKind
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
import org.robolectric.annotation.Config

/** What a question HQ asked looks like in the shade: its words, which buttons, and that a pick or a typed reply goes to the ask. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class AskNoticeTest {
    private val c: Context = ApplicationProvider.getApplicationContext()

    @Before fun fresh() {
        c.getSharedPreferences("alerts", Context.MODE_PRIVATE).edit().clear().commit()
    }

    private fun item(risk: String = "R0", questions: Int = 1, quick: Boolean = true): JSONObject {
        val qs = (1..questions).joinToString(",") { i ->
            """{"id":"q$i","header":"Next","question":"What next $i?","multi":false,"options":[{"id":"a","label":"Start 023 and 024 on the launcher now","recommended":true},{"id":"b","label":"Review 019 first"},{"id":"c","label":"Stop"}]}"""
        }
        val quickJson = if (quick) ""","quick":{"question_id":"q1","options":[{"id":"a","label":"Start 023 and 024 on the launcher now"},{"id":"b","label":"Review 019 first"}]}""" else ""
        return JSONObject(
            """{"id":"val_ask","kind":"action_needed","title":"Next for the launcher","description":"Two tasks are free.","state":"pending",
            "metadata":{"ask":{"ask_id":"ask-1","title":"Next for the launcher","context":"Two tasks are free.","risk":"$risk","status":"pending","questions":[$qs]$quickJson}},
            "actions":["ask_answer","snooze","dismiss"]}""",
        )
    }

    private fun build(o: JSONObject): Notification {
        val card = InboxWords.card(AlertPoster.itemOf(o))
        assertEquals(CardKind.Ask, card.kind)
        return AlertPoster.build(c, card, details = false, quiet = false)
    }

    private fun title(n: Notification) = n.extras.getCharSequence(Notification.EXTRA_TITLE).toString()
    private fun text(n: Notification) = n.extras.getCharSequence(Notification.EXTRA_TEXT).toString()
    private fun buttons(n: Notification) = n.actions.orEmpty().map { it.title.toString() }

    @Test fun aLowRiskOneQuestionAskHasTwoOptionButtonsAndOther() {
        val n = build(item())
        assertEquals("Next for the launcher", title(n))
        assertEquals("Two tasks are free.", text(n))
        assertEquals(listOf("Start 023 and 024 on th…", "Review 019 first", "Other"), buttons(n))
        val other = n.actions.last()
        assertNotNull(other.remoteInputs)
        assertEquals(AnswerReceiver.KEY_ASK_OTHER, other.remoteInputs.single().resultKey)
        assertNull(n.actions.first().remoteInputs)
        assertEquals(Notification.VISIBILITY_PUBLIC, n.visibility)
    }

    /** Typed words go to a helper as the owner's own, so a phone picked up locked must not be able to send them. */
    @Test fun otherAsksForTheUnlockAndTheOptionsFollowTheLockScreenSwitch() {
        assertEquals(listOf(false, false, true), build(item()).actions.map { it.isAuthenticationRequired })
        AlertPoster.setLockAnswers(c, false)
        assertEquals(listOf(true, true, true), build(item()).actions.map { it.isAuthenticationRequired })
    }

    @Test fun theWatchKeepsItsOptionsWithNoUnlock() {
        AlertPoster.setLockAnswers(c, false)
        AlertPoster.setWristMode(c, true)
        assertEquals(listOf(false, false), build(item()).actions.take(2).map { it.isAuthenticationRequired })
    }

    @Test fun aQuestionThatHoldsAKeyKeepsItOffTheLockScreen() {
        val o = item()
        val key = "sk-" + "ant-" + "a1B2c3D4".repeat(6)
        o.getJSONObject("metadata").getJSONObject("ask").put("context", "Use $key for this?")
        for (watch in listOf(false, true)) {
            AlertPoster.setWristMode(c, watch)
            val n = build(o)
            assertEquals("HQ has a question", title(n))
            assertFalse(n.extras.toString().contains(key))
            assertEquals(listOf("Open"), buttons(n))
            assertEquals(Notification.VISIBILITY_PRIVATE, n.visibility)
        }
    }

    @Test fun aHigherRiskAskOffersNoOptionButtonButStillOther() {
        val n = build(item(risk = "R2", quick = false))
        assertEquals(listOf("Other"), buttons(n))
    }

    @Test fun anAskWithSeveralQuestionsOffersOpenAlone() {
        val n = build(item(questions = 2, quick = false))
        assertEquals(listOf("Open"), buttons(n))
    }

    @Test fun withHqsWordsSwitchedOffTheNoticeIsGeneralAndHasNoButtons() {
        AlertPoster.setShowReplyText(c, false)
        val n = build(item())
        assertEquals("HQ has a question", title(n))
        assertFalse(text(n).contains("Two tasks"))
        assertEquals(listOf("Open"), buttons(n))
        assertEquals(Notification.VISIBILITY_PRIVATE, n.visibility)
    }

    @Test fun theWatchGetsAPlainLineTwoOptionsAndOpenInPlaceOfOther() {
        AlertPoster.setWristMode(c, true)
        val n = build(item())
        assertEquals(listOf("Start 023 and 024 on th…", "Review 019 first", "Open"), buttons(n))
        assertTrue(title(n).isNotBlank())
        assertEquals("Next for the launcher", text(n))
    }

    @Test fun anOptionButtonCarriesTheAskAndTheQuestionAndTheOption() {
        val n = build(item())
        val shadow = org.robolectric.Shadows.shadowOf(n.actions.first().actionIntent)
        val i = shadow.savedIntent
        assertEquals("ask-1", i.getStringExtra("ask_id"))
        assertEquals("q1", i.getStringExtra("ask_question"))
        assertEquals("a", i.getStringExtra("ask_option"))
        assertEquals(CardKind.Ask.name, i.getStringExtra("kind"))
    }

    @Test fun buttonNamesAreTidiedAndCut() {
        assertEquals("Go now", NoticeWords.buttonLabel("  Go   now "))
        assertEquals(NoticeWords.BUTTON_MAX, NoticeWords.buttonLabel("x".repeat(60)).length)
    }

    @Test fun anAskStillCountsAsNeedingTheOwner() {
        assertTrue(AlertPoster.needsYou(item()))
    }
}
