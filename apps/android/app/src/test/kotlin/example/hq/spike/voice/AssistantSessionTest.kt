package example.hq.spike.voice

import android.app.KeyguardManager
import android.content.Context
import android.os.Looper
import android.service.voice.VoiceInteractionSession
import androidx.test.core.app.ApplicationProvider
import java.time.Duration
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowVoiceInteractionSession

/** Holding Home: the sheet opens once per press, and Android putting the session away early never ends the app. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [33])
class AssistantSessionTest {
    private val context = ApplicationProvider.getApplicationContext<Context>()
    private lateinit var session: AssistantSession
    private lateinit var shadow: ShadowVoiceInteractionSession
    private val asked = VoiceInteractionSession.SHOW_WITH_ASSIST or VoiceInteractionSession.SHOW_WITH_SCREENSHOT
    private val hidden = IllegalStateException("Cannot start assistant activity on a hidden session")

    @Before fun setUp() {
        session = AssistantSession(context)
        shadow = shadowOf(session)
        shadow.create()
    }

    private fun opened() = shadow.assistantActivityIntents.size

    private fun waitedOut() = shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(AssistantSession.CONTEXT_WAIT_MS + 100))

    @Test fun theSheetOpensOnceWhenEverythingHasCome() {
        session.onShow(null, asked)
        assertEquals(0, opened())
        session.onHandleAssist(null, null, null)
        session.onHandleScreenshot(null)
        waitedOut()
        assertEquals(1, opened())
        assertEquals(VoiceActivity::class.java.name, shadow.lastAssistantActivityIntent?.component?.className)
    }

    @Test fun aScreenThatNeverComesIsNotWaitedForLong() {
        session.onShow(null, asked)
        waitedOut()
        assertEquals(1, opened())
    }

    @Test fun aSessionPutAwayBeforeTheScreenCameIsShownAgainAndOpensOnce() {
        session.onShow(null, asked)
        session.onHide()
        assertEquals("shown again, the sheet opens at once", 1, opened())
        // This is what ended the app: what was read of the screen came late, and Android throws when a session it has put away opens something.
        shadow.setStartAssistantActivityException(hidden)
        session.onHandleAssist(null, null, null)
        session.onHandleScreenshot(null)
        waitedOut()
        assertEquals(1, opened())
    }

    @Test fun aRefusalFromAndroidIsNotACrashAndTheNextPressWorks() {
        shadow.setStartAssistantActivityException(hidden)
        session.onShow(null, asked)
        waitedOut()
        assertEquals(0, opened())
        shadow.setStartAssistantActivityException(null)
        session.onShow(null, 0)
        assertEquals(1, opened())
    }

    @Test fun androidTidyingItsWindowsOpensTheSheetInsteadOfDroppingThePress() {
        session.onShow(null, asked)
        session.onCloseSystemDialogs()
        assertEquals(1, opened())
        waitedOut()
        assertEquals(1, opened())
    }

    @Test fun backCallsThePressOff() {
        session.onShow(null, asked)
        session.onBackPressed()
        session.onHide()
        session.onHandleAssist(null, null, null)
        session.onHandleScreenshot(null)
        waitedOut()
        assertEquals(0, opened())
    }

    @Test fun aLockedPhoneOpensNothingEvenWhenTheScreenComesLater() {
        shadowOf(context.getSystemService(KeyguardManager::class.java)).setKeyguardLocked(true)
        session.onShow(null, asked)
        session.onHandleAssist(null, null, null)
        session.onHandleScreenshot(null)
        waitedOut()
        assertEquals(0, opened())
    }
}
