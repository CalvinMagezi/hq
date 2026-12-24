package example.hq.spike.ui.chat.blocks

import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test

class RichTextTest {
    private val path = "Notebooks/Projects/Agent-HQ/Remote-Coding-Agent-Sandboxes-Assessment.md"

    private fun links(text: String): Pair<String, List<String>> {
        val opened = mutableListOf<String>()
        val a = inlineText(text, InlineLinks({ opened += it }, {}))
        return a.text to a.getLinkAnnotations(0, a.length).map { (it.item as LinkAnnotation.Clickable).tag }
    }

    @Test fun aSingleTickNotePathIsALinkWithNoTicks() {
        val (text, tags) = links("saved in `$path` today")
        assertEquals("saved in $path today", text)
        assertEquals(listOf("note:$path"), tags)
    }

    @Test fun aDoubleTickNotePathIsALinkWithNoTicksAroundIt() {
        val (text, tags) = links("saved in ``$path`` today")
        assertFalse(text.contains('`'))
        assertEquals("saved in $path today", text)
        assertEquals(listOf("note:$path"), tags)
    }

    @Test fun otherCodeStaysCodeAndEveryTickIsConsumed() {
        val (text, tags) = links("run ``make test`` or `make`, then ``a`` `b`")
        assertEquals("run make test or make, then a b", text)
        assertEquals(emptyList<String>(), tags)
    }

    @Test fun anEventLinkIsLiveOnlyInItsExactShape() {
        val (_, good) = links("see [Dentist](hq://calendar/event/7?begin=1&end=2)")
        assertEquals(listOf("calendar:7"), good)
        val (text, bad) = links("see [Dentist](hq://calendar/event/7?begin=1&end=2&x=3) and [x](content://com.android.calendar/events/7)")
        assertEquals("see Dentist and x", text)
        assertEquals(emptyList<String>(), bad)
    }

    @Test fun aLongIdIsAShortChipWhenTheHandlerIsSetAndStaysWholeInCodeOrWithout() {
        val ses = "hs-claude-1a2b3c4d5e"
        val tapped = mutableListOf<String>()
        val chip = inlineText("Sent to $ses now, see `ssh $ses`", InlineLinks({}, {}, onOpenId = { tapped += it }))
        assertEquals("Sent to claude …4d5e now, see ssh $ses", chip.text)
        val links = chip.getLinkAnnotations(0, chip.length).map { (it.item as LinkAnnotation.Clickable).tag }
        assertEquals(listOf("id:$ses"), links)
        // Without the handler the words are left exactly as they came.
        assertEquals("Sent to $ses now", inlineText("Sent to $ses now", InlineLinks({}, {})).text)
    }

    /** Each run of [text] as drawn with the letters of its marks: b bold, i italic, s struck out, c code. */
    private fun marks(text: String): List<Pair<String, String>> {
        val a = inlineText(text, InlineLinks({}, {}))
        return a.spanStyles.map { r ->
            val st = r.item
            a.text.substring(r.start, r.end) to listOfNotNull(
                "b".takeIf { st.fontWeight == FontWeight.Bold }, "i".takeIf { st.fontStyle == FontStyle.Italic },
                "s".takeIf { st.textDecoration == TextDecoration.LineThrough }, "c".takeIf { st.fontFamily == FontFamily.Monospace },
            ).joinToString("")
        }
    }

    @Test fun marksAreDrawnAndNeverShown() {
        assertEquals(listOf("really" to "i", "very" to "i", "old" to "s"), marks("*really* and _very_ ~~old~~"))
        assertEquals(listOf("both" to "b", "both" to "i"), marks("***both***"))
        assertEquals(listOf("Run make now" to "b", "make" to "c"), marks("**Run `make` now**"))
        assertEquals("Run make now, both and really", links("**Run `make` now**, ***both*** and *really*").first)
        assertEquals("over\ntwo lines", links("**over\ntwo lines**").first)
    }

    @Test fun signsThatAreNotMarksStayAsTheyWereWritten() {
        for (plain in listOf("2 * 3 * 4", "*.kt and *.rs", "a_name_like_this", "__init__", "5 ** 2", "~5 or ~6", "* alone", "snake_ and _case"))
            assertEquals(plain, links(plain).first)
        assertEquals("*not italic* and a[0]", links("""\*not italic\* and a\[0\]""").first)
        assertEquals("one\ntwo", links("one<br>two").first)
    }

    @Test fun aLinkInsideBoldWordsIsLiveAndALinksOwnMarksAreDrawn() {
        val (text, tags) = links("**Read [the plan](Projects/Plan.md) and [[Notes/Day]]**")
        assertEquals("Read the plan and Notes/Day", text)
        assertEquals(listOf("note:Projects/Plan.md", "note:Notes/Day"), tags)
        assertEquals("PR 12\u2197", links("[**PR 12**](https://example.com/12)").first)
    }

    @Test fun aWrittenOutAddressIsLiveWithoutTheEndOfItsSentence() {
        fun url(text: String) = links(text).second
        assertEquals(listOf("url:https://example.com/a_b_c"), url("See https://example.com/a_b_c."))
        assertEquals(listOf("url:https://example.com/x"), url("(see https://example.com/x)"))
        assertEquals(listOf("url:https://example.com/wiki/A_(b)"), url("https://example.com/wiki/A_(b), then"))
        assertEquals(listOf("url:https://example.com/x"), url("<https://example.com/x>"))
        assertEquals("(see https://example.com/x\u2197)", links("(see https://example.com/x)").first)
        assertEquals(emptyList<String>(), url("`curl https://example.com`"))
    }

    @Test fun withNothingToTapALinkIsOnlyItsWords() {
        val cell = inlineText("**[PR 12](https://example.com/12)** in `Notes/Day.md`", null)
        assertEquals("PR 12 in Notes/Day.md", cell.text)
        assertEquals(0, cell.getLinkAnnotations(0, cell.length).size)
    }

    @Test(timeout = 2_000) fun aLongLineOfHalfOpenMarksIsReadQuickly() {
        links("*a **b _c ~~d [e ".repeat(400))
        links("https://" + "(".repeat(4_000) + ")".repeat(4_000))
    }
}
