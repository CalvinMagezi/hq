package example.hq.spike.capture

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class NeedsStampTest {
    private val t0 = 1_000_000_000L
    private fun facts(count: Int, title: String?, at: Long, clock: String = "10:00") = NeedsFacts(count, title, clock, at)

    @Test fun the_first_answer_is_saved_and_drawn() {
        val step = NeedsStamp.decide(NeedsFacts(0, null, "", 0L), 0, null, t0, "10:00")
        assertEquals(NeedsStamp.Step(persist = true, render = true), step)
    }

    @Test fun a_new_count_or_title_is_saved_and_drawn_at_once() {
        assertEquals(NeedsStamp.Step(true, true), NeedsStamp.decide(facts(1, "Pay rent", t0), 2, "Pay rent", t0 + 20_000, "10:00"))
        assertEquals(NeedsStamp.Step(true, true), NeedsStamp.decide(facts(1, "Pay rent", t0), 1, "Call Sam", t0 + 20_000, "10:00"))
    }

    @Test fun the_same_answer_with_items_draws_nothing_and_saves_only_now_and_then() {
        val old = facts(2, "Pay rent", t0)
        assertEquals(NeedsStamp.Step(false, false), NeedsStamp.decide(old, 2, "Pay rent", t0 + 20_000, "10:00"))
        assertEquals(NeedsStamp.Step(false, false), NeedsStamp.decide(old, 2, "Pay rent", t0 + NeedsStamp.SAVE_EVERY_MS - 1, "10:01"))
        // Saved again before the widget could read as stale, still without a redraw: nothing on it shows the time.
        assertEquals(NeedsStamp.Step(true, false), NeedsStamp.decide(old, 2, "Pay rent", t0 + NeedsStamp.SAVE_EVERY_MS, "10:02"))
    }

    @Test fun a_quiet_widget_is_drawn_again_when_the_minute_it_prints_moves() {
        val old = facts(0, null, t0, clock = "10:00")
        assertFalse(NeedsStamp.decide(old, 0, null, t0 + 20_000, "10:00").render)
        assertEquals(NeedsStamp.Step(true, true), NeedsStamp.decide(old, 0, null, t0 + 40_000, "10:01"))
    }

    @Test fun an_answer_after_a_long_silence_clears_the_stale_line() {
        val old = facts(2, "Pay rent", t0)
        val step = NeedsStamp.decide(old, 2, "Pay rent", t0 + NeedsStamp.STALE_MS + 1, "10:11")
        assertTrue(step.persist && step.render)
    }

    @Test fun the_save_gap_stays_well_inside_the_stale_age() {
        assertTrue(NeedsStamp.SAVE_EVERY_MS * 3 < NeedsStamp.STALE_MS)
    }
}
