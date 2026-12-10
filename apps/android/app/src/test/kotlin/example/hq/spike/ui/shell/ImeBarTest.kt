package example.hq.spike.ui.shell

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ImeBarTest {
    @Test fun theBarIsSqueezedByExactlyWhatTheKeyboardCovers() {
        assertEquals(168, ImeBar.height(168, 0))
        assertEquals(118, ImeBar.height(168, 50))
        assertEquals(0, ImeBar.height(168, 168))
        assertEquals(0, ImeBar.height(168, 900))
    }

    @Test fun theScreenAboveTheBarMovesInOneLineAsTheKeyboardRises() {
        // The message box sits above max(bar, keyboard): the bar's room plus the keyboard's padding never has a step in it.
        val bar = 168
        var last = bar
        for (ime in 0..900 step 12) {
            val above = ImeBar.height(bar, ime) + ime
            assertTrue("moved backwards at $ime", above >= last)
            assertTrue("jumped at $ime", above - last <= 12)
            last = above
        }
    }

    @Test fun theBarIsLeftOutOnlyWhenTheKeyboardCoversIt() {
        assertFalse(ImeBar.covers(168f, 0))
        assertFalse(ImeBar.covers(168f, 167))
        assertTrue(ImeBar.covers(168f, 168))
    }
}
