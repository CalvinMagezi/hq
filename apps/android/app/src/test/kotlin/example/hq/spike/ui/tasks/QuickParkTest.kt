package example.hq.spike.ui.tasks

import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Test

class QuickParkTest {
    @Test fun wordsLeftInTheSheetComeBackOnTheNextOpen() {
        val park = QuickPark()
        val typed = QuickState(text = "Call the buyer tomorrow", notes = "ask about price", error = "No reply")
        park.closing(typed)
        val back = park.opening(QuickState())
        assertEquals("Call the buyer tomorrow", back.text)
        assertEquals("ask about price", back.notes)
        assertEquals(typed.key, back.key)
        assertEquals(null, back.error)
    }

    @Test fun theyComeBackOnceOnly() {
        val park = QuickPark()
        park.closing(QuickState(text = "one"))
        park.opening(QuickState())
        val second = QuickState()
        assertSame(second, park.opening(second))
    }

    @Test fun anEmptySheetOrOneThatIsSavingParksNothing() {
        val park = QuickPark()
        park.closing(QuickState(text = "   "))
        park.closing(QuickState(text = "adding", saving = true))
        park.closing(null)
        val fresh = QuickState()
        assertSame(fresh, park.opening(fresh))
    }

    @Test fun aSheetOpenedWithWordsInItIsNotReplaced() {
        val park = QuickPark()
        park.closing(QuickState(text = "old"))
        val given = QuickState(text = "from a link")
        assertSame(given, park.opening(given))
    }
}
