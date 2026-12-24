package example.hq.spike.ui.settings

import example.hq.spike.data.ReminderList
import org.junit.Assert.assertEquals
import org.junit.Test

class RemindersReadTest {
    private val list = ReminderList("Africa/Kampala", 0, emptyList())
    private val upcoming = RemindersRead.Got(list, finished = false)

    @Test fun theOtherTabsListIsNeverShownAsThisOnes() {
        assertEquals(RemindersRead.Loading, upcoming.on(finished = true))
        assertEquals(upcoming, upcoming.on(finished = false))
        assertEquals(RemindersRead.Offline(), RemindersRead.Offline().on(finished = true))
    }

    @Test fun oneMissedReadKeepsTheListAndSaysSo() {
        assertEquals(upcoming.copy(missed = true), upcoming.missed(finished = false, failure = null))
    }

    @Test fun aMissedReadWithNothingOfItsOwnToShowIsAFailure() {
        assertEquals(RemindersRead.Offline(), RemindersRead.Loading.missed(finished = false, failure = null))
        assertEquals(RemindersRead.Offline(), upcoming.missed(finished = true, failure = null))
    }
}
