package example.hq.spike.ui.webhost

import android.content.ClipboardManager
import android.content.Context
import androidx.test.core.app.ApplicationProvider
import example.hq.spike.data.Clip
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

@RunWith(RobolectricTestRunner::class)
class PhoneClipboardTest {
    private val context: Context = ApplicationProvider.getApplicationContext()
    private val clipboard = context.getSystemService(ClipboardManager::class.java)

    @Test
    fun `it writes the text, and marks a password so nothing keeps it`() {
        assertTrue(PhoneClipboard(context).copy("meet at four", false))
        assertEquals("meet at four", clipboard.primaryClip!!.getItemAt(0).text.toString())
        assertFalse(Clip.sensitive(clipboard.primaryClip!!))

        assertTrue(PhoneClipboard(context).copy("made-up-password", true))
        assertTrue(Clip.sensitive(clipboard.primaryClip!!))
    }
}
