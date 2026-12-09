package example.hq.spike.ui.notes

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Test

class NoteSaveKeyTest {
    @Test fun `the same words in the same session carry the same id`() {
        assertEquals(NoteSaveKey.of("s1", "Notebooks/Ideas", "Seeds", "Buy beans"), NoteSaveKey.of("s1", "Notebooks/Ideas", "Seeds", "Buy beans"))
    }

    @Test fun `changed words are a new note`() {
        assertNotEquals(NoteSaveKey.of("s1", "f", "t", "Buy beans"), NoteSaveKey.of("s1", "f", "t", "Buy beans and maize"))
        assertNotEquals(NoteSaveKey.of("s1", "f", "t", "x"), NoteSaveKey.of("s1", "f", "other", "x"))
        assertNotEquals(NoteSaveKey.of("s1", "f", "t", "x"), NoteSaveKey.of("s1", "g", "t", "x"))
    }

    @Test fun `the same words in another editor session are made again`() {
        assertNotEquals(NoteSaveKey.of("s1", "f", "t", "x"), NoteSaveKey.of("s2", "f", "t", "x"))
    }

    @Test fun `the id is short enough for HQ to keep`() {
        assert(NoteSaveKey.of("s", "f", "t", "x".repeat(10_000)).length < 64)
    }
}
