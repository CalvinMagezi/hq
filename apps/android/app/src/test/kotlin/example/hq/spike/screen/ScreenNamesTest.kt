package example.hq.spike.screen

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ScreenNamesTest {
    @Test fun aFieldIsNamedByItsLabelAndNeverByWhatIsInIt() {
        assertEquals("Email", NodeWords.name(true, "", "Email", "you@example.com", "typed"))
        assertEquals("Search", NodeWords.name(true, "", "", "Search", "typed"))
        assertEquals("Authorize", NodeWords.name(false, "", "", "", "Authorize"))
        assertEquals("Close", NodeWords.name(false, "Close", "", "", "x"))
    }

    @Test fun rolesAndValuesAreReadOffTheNode() {
        assertEquals("field", NodeWords.role(true, false, true, "android.widget.EditText", ""))
        assertEquals("radio", NodeWords.role(false, true, true, "android.widget.RadioButton", ""))
        assertEquals("button", NodeWords.role(false, false, true, "android.view.View", "Go"))
        assertEquals("text", NodeWords.role(false, false, false, "android.widget.TextView", "Hi"))
        assertEquals("on", NodeWords.value("checkbox", false, false, true, ""))
        assertEquals("", NodeWords.value("field", true, false, false, "secret"))
        assertEquals("", NodeWords.value("field", false, true, false, "a hint"))
    }

    @Test fun aTouchThatIsNotHqsStopsItForAMinute() {
        var at = 1_000_000L
        val hands = HandsOn { at }
        // Before HQ has done anything, a touch says nothing.
        hands.touch()
        assertFalse(hands.taken())
        hands.hqStep()
        hands.gestureStarts()
        hands.touch()
        hands.gestureEnds()
        // Its own touch, reported a moment late.
        at += 100
        hands.touch()
        assertFalse(hands.taken())
        at += 1_000
        hands.touch()
        assertTrue(hands.taken())
        at += HandsOn.HOLD_OFF_MS
        assertFalse(hands.taken())
        at += HandsOn.REMEMBER_MS
        hands.touch()
        assertFalse(hands.taken())
    }
}
