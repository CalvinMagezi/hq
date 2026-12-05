package example.hq.spike.voice

import androidx.test.core.app.ApplicationProvider
import android.content.Context
import android.media.AudioManager
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class ScreenContextTest {
    private val own = "online.agenthq.app"
    private val youtube = "https://www.youtube.com/watch?v=abc123&si=xyz"

    @Test fun aVideoAddressFromYoutubeIsKeptWholeWithTheSiteAsItsName() {
        val ctx = ScreenContextRules.from("com.google.android.youtube", own, youtube, null, 10L)
        assertNotNull(ctx)
        assertEquals(youtube, ctx!!.address)
        assertEquals("youtube.com", ctx.host)
        assertEquals("youtube.com", ctx.chip())
    }

    @Test fun thePagesOwnTitleBecomesTheChipButNeverPartOfTheQuestion() {
        val ctx = ScreenContextRules.from("com.android.chrome", own, "https://example.com/a", """{"@type":"Article","name":"A long title\nsecond line"}""", 10L)!!
        assertEquals("A long title", ctx.chip())
        assertFalse(ScreenContextRules.withReference("hi", ctx).contains("title"))
    }

    @Test fun onlyWebAddressesWithNoLoginInThemAreAccepted() {
        assertNull(ScreenContextRules.cleanAddress(null))
        assertNull(ScreenContextRules.cleanAddress(""))
        assertNull(ScreenContextRules.cleanAddress("content://media/external/1"))
        assertNull(ScreenContextRules.cleanAddress("file:///sdcard/a.pdf"))
        assertNull(ScreenContextRules.cleanAddress("https://user:pw@example.com/"))
        assertNull(ScreenContextRules.cleanAddress("https://example.com/a b"))
        assertNull(ScreenContextRules.cleanAddress("https://" + "a".repeat(500) + ".com"))
        assertNull(ScreenContextRules.cleanAddress("not a url"))
    }

    @Test fun anAddressThatIsAKeyToSomethingPrivateIsNotAttached() {
        assertNull(ScreenContextRules.cleanAddress("https://example.com/reset?token=abc"))
        assertNull(ScreenContextRules.cleanAddress("https://example.com/file?X-Amz-Signature=abc&sig=1"))
        assertNull(ScreenContextRules.cleanAddress("https://example.com/login?session=1"))
        assertNotNull(ScreenContextRules.cleanAddress("https://example.com/watch?v=1"))
    }

    @Test fun aFragmentIsLeftOffBecauseSinglePageAppsKeepTokensThere() {
        assertEquals("https://example.com/a" to "example.com", ScreenContextRules.cleanAddress("https://example.com/a#access=1"))
    }

    @Test fun bankingMoneyPasswordAndLockScreenAppsAreNeverLookedAt() {
        listOf("com.mtn.mobilemoney", "com.airtel.money", "com.stanbic.bank", "com.x8bit.bitwarden", "com.android.systemui", "com.sec.android.app.launcher", "com.google.android.apps.authenticator2").forEach {
            assertTrue(it, ScreenContextRules.denied(it, own))
            assertNull(it, ScreenContextRules.from(it, own, youtube, null, 1L))
        }
        assertTrue(ScreenContextRules.denied(own, own))
        assertFalse(ScreenContextRules.denied("com.google.android.youtube", own))
        assertFalse(ScreenContextRules.denied(null, own))
    }

    @Test fun theQuestionGainsOneVisibleLineOnlyWhenThereIsAContext() {
        val ctx = ScreenContextRules.from("com.google.android.youtube", own, youtube, null, 10L)
        assertEquals("What is he saying?\n\n(on my screen: $youtube)", ScreenContextRules.withReference("What is he saying?", ctx))
        assertEquals("What is he saying?", ScreenContextRules.withReference("What is he saying?", null))
    }

    @Test fun aNewPressNeverKeepsTheLastOnesPageAndAnOldOneExpires() {
        val ctx = ScreenContextRules.from("com.google.android.youtube", own, youtube, null, 1_000L)
        ScreenContexts.begin(off = false)
        ScreenContexts.set(ctx)
        assertEquals(ctx, ScreenContexts.latest(2_000L))
        assertNull(ScreenContexts.latest(1_000L + 11 * 60_000L))
        ScreenContexts.begin(off = true)
        assertNull(ScreenContexts.latest(2_000L))
        assertTrue(ScreenContexts.systemOff)
        ScreenContexts.begin(off = false)
    }

    @Test fun theHintIsShownThreeTimesAndThenNeverAgain() {
        val app: Context = ApplicationProvider.getApplicationContext()
        app.getSharedPreferences("voice", Context.MODE_PRIVATE).edit().clear().commit()
        repeat(ScreenHint.LIMIT) {
            assertTrue(ScreenHint.due(app))
            ScreenHint.markShown(app)
        }
        assertFalse(ScreenHint.due(app))
    }

    @Test fun pausingTheVideoHoldsFocusOnceAndLetsGoOnRelease() {
        val app: Context = ApplicationProvider.getApplicationContext()
        val pause = MediaPause(app.getSystemService(AudioManager::class.java))
        assertFalse(pause.holding)
        pause.hold()
        pause.hold()
        assertTrue(pause.holding)
        pause.release()
        assertFalse(pause.holding)
        pause.release()
    }

    @Test fun noAudioServiceMeansNothingToPauseAndNothingBreaks() {
        val pause = MediaPause(null)
        pause.hold()
        assertFalse(pause.holding)
        pause.release()
    }
}
