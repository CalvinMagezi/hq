package online.agenthq.keys

import android.os.Looper
import android.text.InputType
import android.view.inputmethod.EditorInfo
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class KeysServiceTest {
    private val context = RuntimeEnvironment.getApplication()

    /** Runs what the background thread hands back until [done] or two seconds have passed. */
    private fun waitFor(done: () -> Boolean) {
        val end = System.nanoTime() + 2_000_000_000
        while (!done() && System.nanoTime() < end) {
            Thread.sleep(5)
            shadowOf(Looper.getMainLooper()).idle()
        }
        assertTrue(done())
    }

    private fun load(store: PersonalStore): Personal {
        var loaded: Personal? = null
        store.load({ true }) { loaded = it }
        waitFor { loaded != null }
        return loaded!!
    }

    @Test
    fun theKeyboardOpensClosesAndGoes() {
        val controller = Robolectric.buildService(KeysService::class.java).create()
        val service = controller.get()
        val box = EditorInfo().apply { inputType = InputType.TYPE_CLASS_TEXT }
        assertNotNull(service.onCreateInputView())
        service.onStartInput(box, false)
        service.onStartInputView(box, false)
        service.onFinishInputView(true)
        service.onFinishInput()
        controller.destroy()
    }

    @Test
    fun whatWasLearnedIsKeptAndForgettingWinsOverASaveOnItsWay() {
        val file = File(context.noBackupFilesDir, "learned")
        val store = PersonalStore(context)
        val personal = load(store)
        personal.keep("boda", midSentence = true)
        assertTrue(personal.changed)
        store.save(personal)
        assertFalse(personal.changed)
        waitFor { file.exists() }
        assertTrue(load(PersonalStore(context)).knows("boda"))

        personal.keep("rolex", midSentence = true)
        PersonalStore.forget(context)
        assertTrue(store.outdated)
        store.save(personal)
        assertEquals("", load(store).save())
        assertFalse(store.outdated)
        assertFalse(file.exists())
    }
}
