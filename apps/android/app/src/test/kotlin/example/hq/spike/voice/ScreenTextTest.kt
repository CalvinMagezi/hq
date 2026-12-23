package example.hq.spike.voice

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ScreenTextTest {
    private class Node(
        override val text: CharSequence? = null,
        override val visible: Boolean = true,
        override val password: Boolean = false,
        private val kids: List<Node> = emptyList(),
    ) : ScreenNode {
        override val childCount get() = kids.size
        override fun child(i: Int): ScreenNode = kids[i]
    }

    private val own = "online.agenthq.app"
    private val longLine = "A sentence long enough to be worth offering to share."

    @Test fun textIsReadTopToBottomOneLinePerPieceWithSpacesTidied() {
        val tree = Node(null, kids = listOf(Node("  First \n piece "), Node(null, kids = listOf(Node("Second   piece")))))
        assertEquals("First piece\nSecond piece", ScreenTextRules.collect(listOf(tree)))
    }

    @Test fun aHiddenPieceAndEverythingUnderItAreLeftOut() {
        val tree = Node(null, kids = listOf(Node("Shown"), Node("Hidden", visible = false, kids = listOf(Node("Also hidden")))))
        assertEquals("Shown", ScreenTextRules.collect(listOf(tree)))
    }

    @Test fun aPasswordFieldIsNeverRead() {
        val tree = Node(null, kids = listOf(Node("Sign in"), Node("hunter2", password = true)))
        assertEquals("Sign in", ScreenTextRules.collect(listOf(tree)))
    }

    @Test fun aRepeatedLineIsKeptOnceInARow() {
        val tree = Node(null, kids = listOf(Node("Same"), Node("Same"), Node("Other"), Node("Same")))
        assertEquals("Same\nOther\nSame", ScreenTextRules.collect(listOf(tree)))
    }

    @Test fun aLongScreenIsCutAtTheLimitHqTakes() {
        val tree = Node(null, kids = (1..2000).map { Node("line number $it of a very long page") })
        val text = ScreenTextRules.collect(listOf(tree))
        assertEquals(ScreenTextRules.MAX_CHARS, text.length)
    }

    @Test fun aVeryDeepTreeEndsInsteadOfOverflowing() {
        var node = Node("leaf")
        repeat(5_000) { node = Node("level", kids = listOf(node)) }
        assertTrue(ScreenTextRules.collect(listOf(node)).length <= ScreenTextRules.MAX_CHARS)
    }

    @Test fun everyWindowsRootIsReadInOrder() {
        assertEquals("One\nTwo", ScreenTextRules.collect(listOf(Node("One"), Node("Two"))))
    }

    @Test fun aScreenWithAlmostNothingOnItMakesNoOffer() {
        assertNull(ScreenTextRules.from("com.android.chrome", own, "Chrome", listOf(Node("Back")), 1L))
    }

    @Test fun anAppThatIsNeverReadGivesNothingEvenWithTextOnIt() {
        val tree = Node(longLine)
        listOf("com.mybank.app", "com.mtn.momo", "com.bitwarden.mobile", own, "com.sec.android.app.launcher").forEach {
            assertNull(it, ScreenTextRules.from(it, own, "App", listOf(tree), 1L))
        }
    }

    @Test fun anAppWithTextGivesAnOfferNamedAfterIt() {
        val t = ScreenTextRules.from("com.android.chrome", own, " Chrome ", listOf(Node(longLine)), 5L)
        assertNotNull(t)
        assertEquals("Chrome", t!!.share.app)
        assertEquals(longLine, t.share.text)
        assertEquals(longLine.length, t.chars)
        assertEquals(5L, t.at)
    }

    @Test fun theSavedQuestionSaysTheTextWentAlongAndFromWhichApp() {
        val ref = ScreenContextRules.withReference("what is this", null, "Chrome")
        assertEquals("what is this\n\n(with the text on my screen from Chrome)", ref)
        assertEquals("q\n\n(with the text on my screen)", ScreenContextRules.withReference("q", null, ""))
        assertFalse(ScreenContextRules.withReference("q", null, null).contains("screen"))
    }

    @Test fun aMoneyMessageIsSpottedSoScreenTextCanStayOut() {
        assertTrue(ScreenTextRules.moneyMessage("You have received UGX 1,234 from <NAME>. New balance: UGX 9,000. ID: 000000001."))
        assertFalse(ScreenTextRules.moneyMessage("The phone costs UGX 1,200,000."))
    }

    @Test fun withholdingScreenTextLeavesTheTextLineOut() {
        val ctx = ScreenContext("https://example.com/a", "example.com", null, 1L)
        assertEquals("q\n\n(on my screen: https://example.com/a)", ScreenContextRules.withReference("q", ctx, "Chrome", textWithheld = true))
        assertEquals("q", ScreenContextRules.withReference("q", null, "Chrome", textWithheld = true))
    }

    @Test fun theAddressLineAndTheTextLineBothShowWhenBothGo() {
        val ctx = ScreenContext("https://example.com/a", "example.com", null, 1L)
        val ref = ScreenContextRules.withReference("q", ctx, "Chrome")
        assertEquals("q\n\n(on my screen: https://example.com/a)\n(with the text on my screen from Chrome)", ref)
    }
}
