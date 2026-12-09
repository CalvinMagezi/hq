package example.hq.spike.ui.chat

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class RowCacheTest {
    private var clock = 1_000L
    private fun cache(max: Int = 200) = RowCache<Int>(ttlMs = 60_000, max = max, now = { clock })

    @Test fun `an answer is fresh for the time given and is still shown after that`() {
        val c = cache()
        c.put("t1", 3)
        clock += 59_000
        assertEquals(3, c.fresh("t1"))
        clock += 2_000
        assertNull(c.fresh("t1"))
        assertEquals(3, c.last("t1"))
    }

    @Test fun `a row never asked about has no answer`() {
        assertNull(cache().last("nope"))
        assertNull(cache().fresh("nope"))
    }

    @Test fun `forgetting makes the next draw ask again`() {
        val c = cache()
        c.put("t1", 3)
        c.forget("t1")
        assertNull(c.last("t1"))
    }

    @Test fun `the oldest answers go first when there are too many`() {
        val c = cache(max = 2)
        c.put("a", 1); c.put("b", 2); c.put("c", 3)
        assertNull(c.last("a"))
        assertEquals(2, c.last("b"))
        assertEquals(3, c.last("c"))
    }

    @Test fun `a newer answer replaces an older one`() {
        val c = cache()
        c.put("a", 1); clock += 61_000; c.put("a", 0)
        assertEquals(0, c.fresh("a"))
    }
}
