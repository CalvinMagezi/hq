package example.hq.spike.modes

import java.time.ZoneId
import java.time.ZonedDateTime
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ModeCoreTest {
    private val zone = ZoneId.of("Africa/Kampala")
    private fun at(h: Int, m: Int = 0, day: Int = 10) = ZonedDateTime.of(2026, 12, day, h, m, 0, 0, zone).toInstant().toEpochMilli()
    private val owner = Levels(Dnd.Off, Ringer.Normal, 8)

    @Test fun aModeLeavesAloneWhatItDoesNotAskFor() {
        val t = ModeMath.target(ModeEffects.of(Mode.Focus), owner, mediaMax = 15)
        assertEquals(Levels(Dnd.Priority, Ringer.Normal, 8), t)
        val meeting = ModeMath.target(ModeEffects.of(Mode.Meeting), owner, 15)
        assertEquals(Levels(Dnd.Priority, Ringer.Vibrate, 0), meeting)
        assertEquals(Levels(Dnd.Priority, Ringer.Normal, 11), ModeMath.target(ModeEffects.of(Mode.Driving), owner, 15))
        assertEquals(owner, ModeMath.target(ModeEffects.of(Mode.Normal), owner, 15))
    }

    @Test fun onlyChangedFieldsAreWritten() {
        val meeting = ModeMath.target(ModeEffects.of(Mode.Meeting), owner, 15)
        assertEquals(Writes(Dnd.Priority, Ringer.Vibrate, 0), ModeMath.writes(owner, meeting))
        val focus = ModeMath.target(ModeEffects.of(Mode.Focus), owner, 15)
        // Meeting to Focus puts the ringer and the volume back, and leaves Do Not Disturb as it is.
        assertEquals(Writes(null, Ringer.Normal, 8), ModeMath.writes(meeting, focus))
        assertTrue(ModeMath.writes(owner, owner).isEmpty)
    }

    @Test fun calendarCountsOnlyMeetingsThatAreOnNow() {
        val now = at(10)
        val slots = listOf(
            Slot(1, at(9, 30), at(10, 30), false),
            Slot(2, at(11), at(12), false),
            Slot(3, at(0), at(23, 59), true),
            Slot(4, at(2), at(14), false),
            Slot(5, at(10), at(10), false),
        )
        assertEquals(listOf("cal:1:${at(9, 30)}"), ModeTriggers.calendar(slots, now).map { it.key })
        assertTrue(ModeTriggers.calendar(slots, at(10, 30)).none { it.mode != Mode.Meeting })
    }

    @Test fun nightWindowCrossesMidnightAndKeepsTheDayItBegan() {
        val c = ModeConfig(night = true, nightStartMin = 22 * 60, nightEndMin = 6 * 60)
        assertEquals("time:night:2026-12-10", ModeTriggers.night(c, at(23), zone)?.key)
        assertEquals("time:night:2026-12-10", ModeTriggers.night(c, at(5, 59, day = 11), zone)?.key)
        assertNull(ModeTriggers.night(c, at(6, 0, day = 11), zone))
        assertNull(ModeTriggers.night(c, at(15), zone))
        assertNull(ModeTriggers.night(c.copy(night = false), at(23), zone))
        assertNull(ModeTriggers.night(c.copy(nightEndMin = c.nightStartMin), at(23), zone))
        val day = ModeConfig(night = true, nightStartMin = 13 * 60, nightEndMin = 15 * 60)
        assertEquals("time:night:2026-12-10", ModeTriggers.night(day, at(14), zone)?.key)
        assertNull(ModeTriggers.night(day, at(15), zone))
    }

    private val meeting = Candidate(Mode.Meeting, Source.Calendar, "cal:1:0")
    private val night = Candidate(Mode.Night, Source.Time, "time:night:2026-12-10")

    @Test fun aWindowStartsAModeAndEndsItWhenOver() {
        val start = ModeEngine.plan(ModeState(), listOf(meeting))
        assertEquals(Mode.Meeting, start.mode)
        assertEquals(Source.Calendar, start.source)
        val running = ModeState(Mode.Meeting, Source.Calendar, "cal:1:0", before = owner)
        assertEquals(Mode.Meeting, ModeEngine.plan(running, listOf(meeting)).mode)
        assertEquals(Mode.Normal, ModeEngine.plan(running, emptyList()).mode)
    }

    @Test fun theCalendarBeatsTheClockAndTheModeDoesNotFlap() {
        assertEquals(Mode.Meeting, ModeEngine.plan(ModeState(), listOf(meeting, night)).mode)
        val inNight = ModeState(Mode.Night, Source.Time, night.key, before = owner)
        // A meeting starting during Night takes over, and Night comes back when it is over.
        assertEquals(Mode.Meeting, ModeEngine.plan(inNight, listOf(meeting, night)).mode)
        assertEquals(Mode.Night, ModeEngine.plan(ModeState(Mode.Meeting, Source.Calendar, "cal:1:0", before = owner), listOf(night)).mode)
        // Night already on stays on while a lower-priority window is also open.
        assertEquals(Mode.Night, ModeEngine.plan(inNight, listOf(night)).mode)
    }

    @Test fun aModeTheOwnerPickedStaysUntilTheOwnerChangesIt() {
        val manual = ModeState(Mode.Focus, Source.Manual, "manual:focus", before = owner)
        assertEquals(Mode.Focus, ModeEngine.plan(manual, emptyList()).mode)
        assertEquals(Mode.Focus, ModeEngine.plan(manual, listOf(meeting)).mode)
    }

    @Test fun aDismissedWindowDoesNotStartAgainAndIsForgottenWhenOver() {
        val s = ModeState(dismissed = setOf(meeting.key, "cal:old:0"))
        val p = ModeEngine.plan(s, listOf(meeting))
        assertEquals(Mode.Normal, p.mode)
        assertEquals(setOf(meeting.key), p.dismissed)
        assertEquals(emptySet<String>(), ModeEngine.plan(s, emptyList()).dismissed)
    }

    @Test fun dismissAllKeepsEveryWindowThatIsOnNow() {
        val s = ModeState(Mode.Meeting, Source.Calendar, meeting.key, before = owner)
        assertEquals(setOf(meeting.key, night.key), ModeEngine.dismissAll(s, listOf(meeting, night)))
    }

    @Test fun stateAndConfigSurviveTheFile() {
        val s = ModeState(Mode.Night, Source.Time, night.key, 5L, Levels(Dnd.Silence, Ringer.Silent, 3), setOf("a", "b"))
        assertEquals(s, ModeWire.stateFromJson(ModeWire.stateToJson(s)))
        val c = ModeConfig(calendar = true, night = true, nightStartMin = 23 * 60 + 30, nightEndMin = 7 * 60)
        assertEquals(c, ModeWire.configFromJson(ModeWire.configToJson(c)))
    }

    @Test fun aDamagedFileReadsAsNormalWithNothingStartedByItself() {
        assertEquals(ModeState(), ModeWire.stateFromJson("not json"))
        assertEquals(ModeConfig(), ModeWire.configFromJson("not json"))
        // A mode with nothing to put back cannot be ended cleanly, so it reads as Normal.
        assertEquals(ModeState(), ModeWire.stateFromJson("{\"mode\":\"meeting\"}"))
        assertEquals(ModeConfig(), ModeConfig().let { ModeWire.configFromJson("{}") })
    }
}
