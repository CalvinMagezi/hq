package online.agenthq.home

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class HomeSearchActionsTest {
    private fun sum(text: String) = (quickAction(text) as? QuickAction.Sum)?.result

    @Test fun sumsAreWorkedOutAsAPhoneCalculatorDoes() {
        assertEquals("295,000", sum("250,000 * 1.18"))
        assertEquals("1,180", sum("1000+18%"))
        assertEquals("900", sum("1000 - 10%"))
        assertEquals("50", sum("200 x 25%"))
        assertEquals("14", sum("2+3*4"))
        assertEquals("20", sum("(2+3)×4"))
        assertEquals("0.333333", sum("1/3"))
        assertEquals("-5", sum("5-10"))
        assertEquals("0.3", sum("0.1+0.2"))
    }

    @Test fun wordsAndLoneNumbersAreNotSums() {
        for (text in listOf("maps", "2048", "18%", "7up", "x", "1/0", "5 +", "(2+3", "1,5+2", "2..5+1", "", "1".repeat(80))) {
            assertNull(text, quickAction(text))
        }
        assertNull(sum("999999999*999999999*999999999"))
    }

    @Test fun numbersAndMobileMoneyCodesGoToTheDialler() {
        assertEquals(QuickAction.Dial("*165#"), quickAction(" *165# "))
        assertEquals(QuickAction.Dial("*165*3#"), quickAction("*165*3#"))
        assertEquals(QuickAction.Dial("0700 000-000"), quickAction("0700 000-000"))
        assertEquals(QuickAction.Dial("+256700000000"), quickAction("+256700000000"))
        assertNull(quickAction("0700"))
    }

    @Test fun timersAreReadInAnyOrder() {
        assertEquals(QuickAction.Timer(600), quickAction("timer 10"))
        assertEquals(QuickAction.Timer(90), quickAction("Timer 90s"))
        assertEquals(QuickAction.Timer(300), quickAction("5 min timer"))
        assertEquals(QuickAction.Timer(7200), quickAction("timer 2 hours"))
        for (text in listOf("timer", "timer 0", "timer 25h", "timer 5 days")) assertNull(text, quickAction(text))
    }

    @Test fun settingsScreensAreFoundByTheStartOfTheirWords() {
        assertEquals(listOf(SystemScreen.Wifi), systemScreens("wif"))
        assertEquals(listOf(SystemScreen.Network), systemScreens("Hotspot"))
        assertEquals(listOf(SystemScreen.Data), systemScreens("data"))
        assertEquals(emptyList<SystemScreen>(), systemScreens("wi"))
        assertEquals(emptyList<SystemScreen>(), systemScreens("maps"))
    }
}
