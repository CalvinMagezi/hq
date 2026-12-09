package example.hq.spike.ui.chat

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class DraftKeeperTest {
    private class Fake : DraftStore {
        val data = mutableMapOf<String, String>()
        var writes = 0
        override fun get(key: String) = data[key].orEmpty()
        override fun put(key: String, text: String) { writes++; data[key] = text }
        override fun remove(key: String) { data.remove(key) }
    }

    private val scope = CoroutineScope(Job() + Dispatchers.Default)
    private val store = Fake()

    @After fun stop() = scope.cancel()

    @Test fun `a draft is read back at once, before it is written`() {
        val keeper = DraftKeeper(store, scope, waitMs = 60_000)
        keeper.save("main", "Check the back")
        assertEquals("Check the back", keeper.read("main"))
        assertEquals(0, store.writes)
    }

    @Test fun `flush writes the last text once`() {
        val keeper = DraftKeeper(store, scope, waitMs = 60_000)
        "Hello there".indices.forEach { keeper.save("main", "Hello there".substring(0, it + 1)) }
        keeper.flush()
        assertEquals("Hello there", store.data["main"])
        assertEquals(1, store.writes)
        keeper.flush()
        assertEquals(1, store.writes)
    }

    @Test fun `typing stops and the text is written after the wait`() = runBlocking {
        val keeper = DraftKeeper(store, scope, waitMs = 30)
        keeper.save("main", "a")
        keeper.save("main", "ab")
        delay(400)
        assertEquals("ab", store.data["main"])
        assertEquals(1, store.writes)
    }

    @Test fun `a sent draft is gone and nothing waiting brings it back`() {
        val keeper = DraftKeeper(store, scope, waitMs = 60_000)
        store.data["main"] = "old"
        keeper.save("main", "typed")
        keeper.clear("main")
        keeper.flush()
        assertNull(store.data["main"])
        assertEquals("", keeper.read("main"))
    }

    @Test fun `an emptied box keeps nothing`() {
        val keeper = DraftKeeper(store, scope, waitMs = 60_000)
        store.data["main"] = "old"
        keeper.save("main", "")
        assertEquals("", keeper.read("main"))
        keeper.flush()
        assertNull(store.data["main"])
    }

    @Test fun `leaving an edit gives back the draft that was set aside and drops the old files`() {
        val old = PendingFile("1", "", "old.pdf", 10, "application/pdf", FileStatus.Ready)
        val added = PendingFile("2", "content://x", "new.jpg", 10, "image/jpeg", FileStatus.Ready)
        val s = ChatUiState(draft = "the edited words", editing = "m1", files = listOf(old, added)).afterEdit("what I was typing")
        assertEquals("what I was typing", s.draft)
        assertNull(s.editing)
        assertEquals(listOf(added), s.files)
    }
}
