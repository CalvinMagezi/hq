package example.hq.spike.voice

import example.hq.spike.ui.chat.DraftStore
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.cancel
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class VoiceDraftTest {
    private val scope = CoroutineScope(Dispatchers.Unconfined)
    private val saved = HashMap<String, String>()
    private val store = object : DraftStore {
        override fun get(key: String) = saved[key].orEmpty()
        override fun put(key: String, text: String) { saved[key] = text }
        override fun remove(key: String) { saved.remove(key) }
    }
    private var clock = 1_000_000L

    @After fun end() = scope.cancel()

    private fun draft() = VoiceDraft(store, scope) { clock }

    @Test fun unsentWordsComeBackInANewDraftKeeperAfterTheyWereWritten() {
        val first = draft()
        first.save("I wanted us to see\nwhether you are able to")
        first.flush()
        assertEquals("I wanted us to see\nwhether you are able to", draft().load())
    }

    @Test fun wordsWaitingToBeWrittenAreStillReadBack() {
        val d = draft()
        d.save("half a thought")
        assertEquals("half a thought", d.load())
    }

    @Test fun oldWordsAreDroppedNotBroughtBack() {
        val d = draft()
        d.save("yesterday's thought")
        d.flush()
        clock += VoiceDraft.KEEP_MS + 1
        assertNull(draft().load())
        assertEquals("", saved[VoiceDraft.KEY].orEmpty())
    }

    @Test fun clearingAndBlankTextBothLeaveNothing() {
        val d = draft()
        d.save("words")
        d.flush()
        d.save("   ")
        d.flush()
        assertNull(d.load())
        d.save("more")
        d.flush()
        d.clear()
        assertNull(draft().load())
    }

    @Test fun anUnreadableSavedValueIsTreatedAsNothing() {
        saved[VoiceDraft.KEY] = "not a date\ntext"
        assertNull(draft().load())
        saved[VoiceDraft.KEY] = "garbled"
        assertNull(draft().load())
    }
}
