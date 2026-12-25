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
        assertFalse("a user in front of the authority hides nothing", ShareRules.readable("content", "0@$me.files", me))
        assertFalse(ShareRules.readable("content", "0@1@$me.files", me))
        assertTrue(ShareRules.readable("content", "10@media", me))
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

class ShareGateTest {
    private val up = SharedStatus.Uploading
    private val ready = SharedStatus.Ready

    @org.junit.Test fun `ready files go`() {
        org.junit.Assert.assertEquals(SendGate.Go, ShareRules.gate(listOf(ready, ready)))
    }

    @org.junit.Test fun `an upload still going waits`() {
        org.junit.Assert.assertEquals(SendGate.Uploading, ShareRules.gate(listOf(ready, up)))
    }

    @org.junit.Test fun `a failed file is retried or removed first, not left behind in silence`() {
        org.junit.Assert.assertEquals(SendGate.Fix, ShareRules.gate(listOf(ready, SharedStatus.Failed)))
        org.junit.Assert.assertEquals(SendGate.Fix, ShareRules.gate(listOf(ready, SharedStatus.TooBig)))
        org.junit.Assert.assertEquals(SendGate.Fix, ShareRules.gate(listOf(SharedStatus.Empty)))
    }

    @org.junit.Test fun `no files has nothing to send`() {
        org.junit.Assert.assertEquals(SendGate.Nothing, ShareRules.gate(emptyList()))
    }
}
