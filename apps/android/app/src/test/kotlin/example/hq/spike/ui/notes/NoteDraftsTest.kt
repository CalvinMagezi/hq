package example.hq.spike.ui.notes

import android.content.Context
import androidx.compose.ui.text.input.TextFieldValue
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** The words of an editor that was never saved: they come back, they never land on somebody else's change, and a saved note leaves none behind. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class NoteDraftsTest {
    private val prefs = ApplicationProvider.getApplicationContext<Context>().getSharedPreferences("drafts-test", Context.MODE_PRIVATE)
    private val drafts = NoteDrafts(prefs)
    private val path = "Notebooks/Projects/Shop/Prices.md"

    private fun open(body: String, hash: String?) = NoteDrafts.editor(path, "Projects › Shop", "Prices", body, hash, drafts.find(path))

    private fun WriteState.type(text: String) = NoteDrafts.typed(this, TextFieldValue(text)).also(drafts::keep)

    @Test fun aDraftComesBackOverTheSameNote() {
        open("Sugar 4,200", "h1").type("Sugar 4,500")
        val again = open("Sugar 4,200", "h1")
        assertEquals("Sugar 4,500", again.text.text)
        assertEquals(SaveStatus.Unsaved, again.status)
        assertNull(again.conflict)
    }

    @Test fun aDraftOverANoteThatChangedSinceIsAConflictAndKeepsItsOldBase() {
        open("Sugar 4,200", "h1").type("Sugar 4,500")
        val again = open("Sugar 4,200\nSalt 1,800", "h2")
        assertEquals("Sugar 4,500", again.text.text)
        // Saved with the hash it was written over, so HQ refuses it rather than dropping the salt.
        assertEquals("h1", again.base)
        assertNotNull(again.conflict)
    }

    @Test fun aDraftFromBeforeTheBaseWasKeptStillOpens() {
        prefs.edit().putString(path, "Sugar 4,500").commit()
        val again = open("Sugar 4,200", "h2")
        assertEquals("Sugar 4,500", again.text.text)
        assertEquals("h2", again.base)
        assertNull(again.conflict)
    }

    @Test fun typingBackToTheSavedWordsLeavesNoDraft() {
        open("Sugar 4,200", "h1").type("Sugar").type("Sugar 4,200")
        assertNull(drafts.find(path))
    }

    @Test fun aNewNoteBringsItsTitleBackToo() {
        val w = NoteDrafts.titled(NoteDrafts.blank("Notebooks/Inbox", null), "Supplier list").also(drafts::keep)
        w.type("Call on Friday")
        val again = NoteDrafts.blank("Notebooks/Inbox", drafts.find(null, "Notebooks/Inbox"))
        assertEquals("Supplier list", again.title)
        assertEquals("Call on Friday", again.text.text)
        assertEquals(SaveStatus.Unsaved, again.status)
    }

    @Test fun aNewNoteSavedInAnotherFolderLeavesNoDraftInTheFirst() {
        val moved = NoteDrafts.blank("Notebooks/Inbox", null).type("Call on Friday").copy(folder = "Notebooks/Projects/Shop").type("Call on Friday at nine")
        drafts.forget(moved)
        assertNull(drafts.find(null, "Notebooks/Inbox"))
        assertNull(drafts.find(null, "Notebooks/Projects/Shop"))
    }

    @Test fun nothingTypedIsTakenWhileASaveIsOnItsWay() {
        val saving = open("Sugar 4,200", "h1").type("Sugar 4,500").copy(status = SaveStatus.Saving)
        assertSame(saving, NoteDrafts.typed(saving, TextFieldValue("Sugar 4,500 and salt")))
        assertSame(saving, NoteDrafts.titled(saving, "Other"))
        assertEquals("Sugar 4,500 and salt", NoteDrafts.typed(saving.copy(status = SaveStatus.Failed), TextFieldValue("Sugar 4,500 and salt")).text.text)
    }
}
