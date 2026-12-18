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
}
