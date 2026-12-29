package example.hq.spike.ui.page

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SealedPageTest {
    @Test
    fun aPageIsToldByItsName() {
        assertTrue(SealedPage.isPage("Prices.HTML"))
        assertTrue(SealedPage.isPage("a.htm"))
        assertFalse(SealedPage.isPage("a.html.pdf"))
        assertFalse(SealedPage.isPage("html"))
    }

    @Test
    fun thePolicyGoesAheadOfAnythingThatCouldHideIt() {
        val sly = "<!-- <head> --><html><head></head><body>hi</body></html>"
        val out = SealedPage.seal(sly)
        assertTrue(out.indexOf("Content-Security-Policy") < out.indexOf("<!--"))
        assertEquals(out, SealedPage.seal(out))
        assertEquals(out, SealedPage.seal("\uFEFF$sly"))
    }

    /** HQ's own seal and the phone's are the same words, so a delivered page is not sealed twice. */
    @Test
    fun thePolicyMatchesTheHubs() {
        val rust = generateSequence(File("").absoluteFile) { it.parentFile }
            .map { File(it, "crates/hq-tool-api/src/files.rs") }.first { it.isFile }.readText()
        val policy = SealedPage.seal("").substringAfter("content=\"").substringBefore("\"")
        assertTrue(rust.contains("\"$policy\""))
    }
}
