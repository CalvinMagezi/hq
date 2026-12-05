package example.hq.spike.share

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ShareRulesTest {
    private val me = "example.hq.spike"

    @Test fun `only a content address from another app is read`() {
        assertTrue(ShareRules.readable("content", "com.whatsapp.provider.media", me))
        assertTrue(ShareRules.readable("CONTENT", "media", me))
    }

    @Test fun `a file address is refused so another app cannot point into the app's own storage`() {
        assertFalse(ShareRules.readable("file", "", me))
        assertFalse(ShareRules.readable("file", null, me))
        assertFalse(ShareRules.readable(null, "media", me))
        assertFalse(ShareRules.readable("http", "example.com", me))
    }

    @Test fun `an address HQ serves itself is refused`() {
        assertFalse(ShareRules.readable("content", me, me))
        assertFalse(ShareRules.readable("content", "$me.files", me))
        assertFalse(ShareRules.readable("content", "Example.HQ.Spike.files", me))
        assertFalse(ShareRules.readable("content", "", me))
        assertTrue(ShareRules.readable("content", "example.hq.spikey", me))
    }

    @Test fun `a selection goes as a quoted block under the question`() {
        val m = ShareRules.selectionMessage("What does this mean?", "first line\nsecond line", "Tell me about this.", "(cut)", "Selected text:")
        assertEquals("What does this mean?\n\nSelected text:\n> first line\n> second line", m)
    }

    @Test fun `no question uses the fallback line`() {
        val m = ShareRules.selectionMessage("  ", "words", "Tell me about this.", "(cut)", "Selected text:")
        assertTrue(m.startsWith("Tell me about this.\n\n"))
        assertEquals("Look at this.", ShareRules.fileMessage("", "Look at this."))
        assertEquals("What is it?", ShareRules.fileMessage(" What is it? ", "Look at this."))
    }

    @Test fun `a long selection is cut and says so`() {
        val long = "a".repeat(ShareRules.MAX_SELECTION_CHARS + 50)
        val m = ShareRules.selectionMessage("q", long, "f", "(cut)", "S:")
        assertTrue(m.endsWith("\n(cut)"))
        assertEquals(ShareRules.MAX_SELECTION_CHARS + 2, m.lines()[3].length)
        val (kept, cut) = ShareRules.clip("short")
        assertEquals("short", kept)
        assertFalse(cut)
    }
}
