package example.hq.spike.ui.shell

import example.hq.spike.ui.inbox.InboxWords
import java.time.LocalTime
import java.time.ZoneOffset
import java.util.Locale
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Test

class PhoneClockTest {
    private val locale = Locale.getDefault()

    @Before fun english() = Locale.setDefault(Locale.US)

    @After fun putBack() {
        PhoneClock.is24Hour = true
        Locale.setDefault(locale)
    }

    @Test fun timesFollowThePhonesOwnClockSetting() {
        PhoneClock.is24Hour = true
        assertEquals("14:05", PhoneClock.time(LocalTime.of(14, 5)))
        PhoneClock.is24Hour = false
        assertEquals("2:05 PM", PhoneClock.time(LocalTime.of(14, 5)))
        assertEquals("2:05 PM", InboxWords.clock("2026-10-21T14:05:00Z", ZoneOffset.UTC))
    }
}
