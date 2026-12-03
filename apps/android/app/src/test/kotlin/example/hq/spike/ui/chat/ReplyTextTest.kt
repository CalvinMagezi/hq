package example.hq.spike.ui.chat

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** The name a note or a task takes from a reply. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class ReplyTextTest {
    @Test fun theFirstHeadingNamesIt() {
        assertEquals("Supplier quote comparison", ReplyText.title("Some lead-in.\n\n## Supplier quote comparison\n\nThe new quote is lower."))
    }

    @Test fun withoutAHeadingTheFirstSentenceDoes() {
        assertEquals("The new quote is lower per unit", ReplyText.title("The new quote is lower per unit. Delivery is billed on top."))
    }

    @Test fun marksAreTakenOut() {
        assertEquals("Saved the comparison as a note", ReplyText.title("**Saved** the [comparison](https://example.com/a) as a `note`."))
    }

    @Test fun aLongSentenceIsCutOnAWord() {
        val title = ReplyText.title("word ".repeat(40).trim() + ".")
        assertTrue(title.endsWith("…"))
        assertTrue(title.length <= 60)
        assertFalse(title.dropLast(1).endsWith(" "))
    }

    @Test fun nothingToNameItByIsEmpty() {
        assertEquals("", ReplyText.title(null))
        assertEquals("", ReplyText.title("   \n  "))
    }

    @Test fun onlyTheFirstParagraphIsRead() {
        assertEquals("First paragraph", ReplyText.title("First paragraph\n\nSecond paragraph. Third."))
    }

    @Test fun shortTextIsNotCut() {
        assertEquals("short", ReplyText.cut("short", 60))
    }
}
