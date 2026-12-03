package example.hq.spike.ui.chat

import android.content.Context
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** The star toast shows for the first three stars on a phone, and only when a star was put on. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class StarToastTest {
    private fun prefs() = ApplicationProvider.getApplicationContext<Context>().getSharedPreferences(StarToastCount.PREFS, Context.MODE_PRIVATE).also { it.edit().clear().commit() }

    @Test fun theFirstThreeStarsShowIt() {
        assertTrue(StarToast.shows(0, true))
        assertTrue(StarToast.shows(1, true))
        assertTrue(StarToast.shows(2, true))
    }

    @Test fun theFourthStarDoesNot() {
        assertFalse(StarToast.shows(3, true))
        assertFalse(StarToast.shows(40, true))
    }

    @Test fun takingAStarOffNeverShowsIt() {
        assertFalse(StarToast.shows(0, false))
    }

    @Test fun theCountStartsAtZeroAndGrowsByOne() {
        val count = StarToastCount(prefs())
        assertEquals(0, count.shown())
        count.record()
        count.record()
        assertEquals(2, count.shown())
    }

    @Test fun theCountSurvivesANewReader() {
        val p = prefs()
        StarToastCount(p).record()
        assertEquals(1, StarToastCount(p).shown())
    }

    @Test fun threeToastsThenNoMore() {
        val count = StarToastCount(prefs())
        var shown = 0
        repeat(6) { if (StarToast.shows(count.shown(), true)) { count.record(); shown++ } }
        assertEquals(StarToast.LIMIT, shown)
    }
}
