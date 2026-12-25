package example.hq.spike.safe

import android.app.Activity
import android.app.KeyguardManager
import android.content.Intent
import android.os.Looper
import android.view.View
import android.view.ViewGroup
import android.widget.Button
import example.hq.spike.R
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import java.io.File

/** Saving a copy of the Vault opens every note, so it asks for the phone's own lock, and never gets in the way of a phone without one. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class SafeModeLockTest {
    private fun open(secure: Boolean): Activity {
        val a = Robolectric.buildActivity(SafeModeActivity::class.java)
        val app = a.get().application
        File(app.filesDir, NotesCopy.VAULT).mkdirs()
        shadowOf(app.getSystemService(KeyguardManager::class.java)).setIsDeviceSecure(secure)
        return a.setup().get()
    }

    private fun buttons(v: View): List<Button> = when (v) {
        is Button -> listOf(v)
        is ViewGroup -> (0 until v.childCount).flatMap { buttons(v.getChildAt(it)) }
        else -> emptyList()
    }

    private fun tapChoose(a: Activity) {
        val label = a.getString(R.string.safe_choose_place)
        val until = System.currentTimeMillis() + 10_000
        while (System.currentTimeMillis() < until) {
            shadowOf(Looper.getMainLooper()).idle()
            buttons(a.window.decorView).firstOrNull { it.text.toString() == label }?.let { it.performClick(); return }
            Thread.sleep(20)
        }
        error("no button to choose a place")
    }

    private fun started(a: Activity) = shadowOf(a).nextStartedActivityForResult

    @Test fun aLockedDownPhoneAsksForItsLockBeforeAPlace() {
        val a = open(secure = true)
        tapChoose(a)
        val ask = started(a)
        assertNotEquals(Intent.ACTION_CREATE_DOCUMENT, ask.intent.action)
        shadowOf(a).receiveResult(ask.intent, Activity.RESULT_OK, null)
        assertEquals(Intent.ACTION_CREATE_DOCUMENT, started(a).intent.action)
    }

    @Test fun withoutTheUnlockNothingIsSaved() {
        val a = open(secure = true)
        tapChoose(a)
        shadowOf(a).receiveResult(started(a).intent, Activity.RESULT_CANCELED, null)
        assertNull(started(a))
    }

    @Test fun aPhoneWithNoLockGoesStraightToThePlace() {
        val a = open(secure = false)
        tapChoose(a)
        assertEquals(Intent.ACTION_CREATE_DOCUMENT, started(a).intent.action)
    }
}
