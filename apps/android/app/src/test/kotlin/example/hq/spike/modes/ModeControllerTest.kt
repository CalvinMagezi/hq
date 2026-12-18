package example.hq.spike.modes

import example.hq.spike.control.AuditLine
import example.hq.spike.control.ControlGate
import example.hq.spike.control.Rung
import java.time.ZoneId
import java.time.ZonedDateTime
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class ModeControllerTest {
    private val zone = ZoneId.of("Africa/Kampala")
    private fun at(h: Int, m: Int = 0) = ZonedDateTime.of(2026, 12, 10, h, m, 0, 0, zone).toInstant().toEpochMilli()

    private class Files(var s: ModeState = ModeState(), var c: ModeConfig = ModeConfig()) : ModeFiles {
        override fun state() = s
        override fun save(s: ModeState) { this.s = s }
        override fun config() = c
    }

    /** A phone with the owner's own settings; every write is recorded. */
    private class Phone(var access: Boolean = true, var failWrites: Boolean = false) : SystemModes {
        var levels = Levels(Dnd.Off, Ringer.Normal, 8)
        val writes = mutableListOf<Writes>()
        override fun hasAccess() = access
        override fun read() = levels
        override fun mediaMax() = 15
        override fun write(w: Writes) {
            if (failWrites) throw SecurityException("no access")
            writes += w
            levels = Levels(w.dnd ?: levels.dnd, w.ringer ?: levels.ringer, w.media ?: levels.media)
        }
    }

    private class Gate(var allow: Boolean = true) : ControlGate {
        val begun = mutableListOf<String>()
        val ended = mutableListOf<Pair<String, AuditLine.Outcome>>()
        val recorded = mutableListOf<Pair<String, AuditLine.Outcome>>()
        override fun begin(rung: Rung, actionName: String): String? = if (allow) actionName.also { begun += it } else null
        override fun end(token: String, actionName: String, rung: Rung, outcome: AuditLine.Outcome) { ended += actionName to outcome }
        override fun record(rung: Rung, actionName: String, outcome: AuditLine.Outcome) { recorded += actionName to outcome }
    }

    private val owner = Levels(Dnd.Off, Ringer.Normal, 8)
    private var now = at(10)
    private val files = Files()
    private val phone = Phone()
    private val gate = Gate()
    private val controller = ModeController(files, phone, gate) { now }

    @Test fun pickingAModeSetsThePhoneAndEndingPutsEverythingBack() {
        assertEquals(SetResult.Done, controller.choose(Mode.Meeting))
        assertEquals(Levels(Dnd.Priority, Ringer.Vibrate, 0), phone.levels)
        assertEquals(owner, files.s.before)
        assertEquals(listOf("mode.set"), gate.begun)
        assertEquals(listOf("mode.set" to AuditLine.Outcome.Ok), gate.ended)
        assertEquals(SetResult.Done, controller.choose(Mode.Normal))
        assertEquals(owner, phone.levels)
        assertEquals(Mode.Normal, files.s.mode)
        assertEquals(null, files.s.before)
    }

    @Test fun movingBetweenModesStillRemembersWhatTheOwnerHad() {
        controller.choose(Mode.Meeting)
        controller.choose(Mode.Focus)
        assertEquals(Levels(Dnd.Priority, Ringer.Normal, 8), phone.levels)
        assertEquals(owner, files.s.before)
        controller.choose(Mode.Normal)
        assertEquals(owner, phone.levels)
    }

    @Test fun withoutDoNotDisturbAccessNothingChanges() {
        phone.access = false
        assertEquals(SetResult.NoAccess, controller.choose(Mode.Focus))
        assertTrue(phone.writes.isEmpty())
        assertEquals(Mode.Normal, files.s.mode)
        assertTrue(gate.begun.isEmpty())
    }

    @Test fun whenTheDoorSaysNoNothingChanges() {
        gate.allow = false
        assertEquals(SetResult.Refused, controller.choose(Mode.Focus))
        assertTrue(phone.writes.isEmpty())
        assertEquals(Mode.Normal, files.s.mode)
    }

    @Test fun aModeIsAlwaysPutBackEvenWhenTheDoorIsShut() {
        controller.choose(Mode.Meeting)
        gate.allow = false
        controller.release()
        assertEquals(owner, phone.levels)
        assertEquals(Mode.Normal, files.s.mode)
        assertEquals(listOf("mode.end" to AuditLine.Outcome.Ok), gate.recorded)
    }

    @Test fun aFailedWriteLeavesNothingSwitchedOn() {
        phone.failWrites = true
        assertEquals(SetResult.Failed, controller.choose(Mode.Meeting))
        assertEquals(Mode.Normal, files.s.mode)
        assertEquals(listOf("mode.set" to AuditLine.Outcome.Failed), gate.ended)
    }

    @Test fun aMeetingStartsAndEndsTheMode() {
        files.c = ModeConfig(calendar = true)
        val meeting = listOf(Slot(7, at(9, 30), at(10, 30), false))
        controller.tick(true, files.c, { meeting }, zone)
        assertEquals(Mode.Meeting, files.s.mode)
        assertEquals(Source.Calendar, files.s.source)
        now = at(10, 31)
        controller.tick(true, files.c, { meeting }, zone)
        assertEquals(Mode.Normal, files.s.mode)
        assertEquals(owner, phone.levels)
    }

    @Test fun nothingIsReadWhileNothingIsSwitchedOn() {
        var reads = 0
        controller.tick(true, ModeConfig(), { reads++; emptyList() }, zone)
        assertEquals(0, reads)
        assertTrue(gate.begun.isEmpty())
    }

    @Test fun theSwitchTurningOffPutsAModeBack() {
        controller.choose(Mode.Focus)
        controller.tick(false, ModeConfig(), { emptyList() }, zone)
        assertEquals(owner, phone.levels)
        assertEquals(Mode.Normal, files.s.mode)
    }

    @Test fun aPickedModeIsNotEndedByTheCalendar() {
        files.c = ModeConfig(calendar = true)
        controller.choose(Mode.Focus)
        controller.tick(true, files.c, { emptyList() }, zone)
        assertEquals(Mode.Focus, files.s.mode)
    }

    @Test fun stopKeepsTheMeetingThatIsOnFromStartingAgain() {
        files.c = ModeConfig(calendar = true)
        val meetingSlots = listOf(Slot(7, at(9, 30), at(10, 30), false))
        controller.tick(true, files.c, { meetingSlots }, zone)
        val live = ModeTriggers.all(files.c, meetingSlots, now, zone)
        controller.release(live)
        assertEquals(Mode.Normal, files.s.mode)
        controller.tick(true, files.c, { meetingSlots }, zone)
        assertEquals(Mode.Normal, files.s.mode)
        // The next meeting is a new window and starts.
        now = at(11)
        val next = listOf(Slot(8, at(11), at(12), false))
        controller.tick(true, files.c, { next }, zone)
        assertEquals(Mode.Meeting, files.s.mode)
    }

    @Test fun pickingNormalDuringAMeetingKeepsItFromStartingAgain() {
        files.c = ModeConfig(calendar = true)
        val meetingSlots = listOf(Slot(7, at(9, 30), at(10, 30), false))
        controller.tick(true, files.c, { meetingSlots }, zone)
        controller.choose(Mode.Normal, ModeTriggers.all(files.c, meetingSlots, now, zone))
        controller.tick(true, files.c, { meetingSlots }, zone)
        assertEquals(Mode.Normal, files.s.mode)
        assertEquals(owner, phone.levels)
    }

    @Test fun aRefusedStartIsNotTriedAgainEveryLook() {
        files.c = ModeConfig(calendar = true)
        gate.allow = false
        val meetingSlots = listOf(Slot(7, at(9, 30), at(10, 30), false))
        repeat(5) { controller.tick(true, files.c, { meetingSlots }, zone) }
        assertTrue(gate.begun.isEmpty())
        gate.allow = true
        // Still inside the five minutes: no new try. After them, it starts.
        controller.tick(true, files.c, { meetingSlots }, zone)
        assertEquals(Mode.Normal, files.s.mode)
        now += 5 * 60_000L + 1
        controller.tick(true, files.c, { meetingSlots }, zone)
        assertEquals(Mode.Meeting, files.s.mode)
    }

    @Test fun missingAccessIsRetriedOnceTheOwnerGivesIt() {
        files.c = ModeConfig(night = true)
        now = at(23)
        phone.access = false
        controller.tick(true, files.c, { emptyList() }, zone)
        controller.tick(true, files.c, { emptyList() }, zone)
        assertEquals(Mode.Normal, files.s.mode)
        phone.access = true
        controller.tick(true, files.c, { emptyList() }, zone)
        assertEquals(Mode.Night, files.s.mode)
        assertEquals(Dnd.Alarms, phone.levels.dnd)
    }
}
