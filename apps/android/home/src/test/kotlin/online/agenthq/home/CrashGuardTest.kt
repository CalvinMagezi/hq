package online.agenthq.home

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class CrashGuardTest {
    @get:Rule val folder = TemporaryFolder()

    @Test fun thirdCrashTriggersRecoveryAcrossRestartsInsideWindow() {
        val file = folder.newFile()
        var now = 1_800_000_000_000L
        val clock = { now }
        assertFalse(CrashGuard(file, clock).needsRecovery())

        CrashGuard(file, clock).recordCrash()
        now += TEN_MINUTES_MS / 2
        CrashGuard(file, clock).recordCrash()
        assertFalse(CrashGuard(file, clock).needsRecovery())

        now += TEN_MINUTES_MS / 2
        CrashGuard(file, clock).recordCrash()
        assertTrue(CrashGuard(file, clock).needsRecovery())
        now++
        assertFalse(CrashGuard(file, clock).needsRecovery())
    }

    @Test fun badLinesDoNotEraseValidCrashesAndFutureEntriesDoNotCount() {
        val file = folder.newFile()
        val now = 1_800_000_000_000L
        file.writeText("bad\n${now - 1}\n${now + 1}\n$now")
        val guard = CrashGuard(file) { now }
        assertFalse(guard.needsRecovery())
        guard.recordCrash()
        assertTrue(guard.needsRecovery())
    }

    @Test fun clockRollbackDiscardsFutureCrashesWhenRecordingAgain() {
        val file = folder.newFile()
        var now = 1_800_000_000_000L
        val guard = CrashGuard(file) { now }
        repeat(3) { guard.recordCrash() }
        assertTrue(guard.needsRecovery())

        now -= TEN_MINUTES_MS / 2
        assertFalse(guard.needsRecovery())
        repeat(2) { guard.recordCrash() }
        assertFalse(guard.needsRecovery())
        guard.recordCrash()
        assertTrue(CrashGuard(file) { now }.needsRecovery())
    }

    @Test fun corruptMarkerStartsFreshAndCanBeReplaced() {
        val file = folder.newFile()
        file.writeText("broken marker\nnot a timestamp")
        val now = 1_800_000_000_000L
        val guard = CrashGuard(file) { now }
        assertFalse(guard.needsRecovery())
        repeat(2) { guard.recordCrash() }
        assertFalse(guard.needsRecovery())
        guard.recordCrash()
        assertTrue(CrashGuard(file) { now }.needsRecovery())
    }

    @Test fun unavailableMarkerDoesNotBreakStartupOrCrashHandling() {
        val guard = CrashGuard(marker = { error("Files directory unavailable") })
        assertFalse(guard.needsRecovery())
        guard.recordCrash()
    }
}
