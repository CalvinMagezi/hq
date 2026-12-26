package example.hq.spike.update

import example.hq.spike.download.NetKind
import example.hq.spike.update.UpdateLogic.AutoWait
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** When an update may install by itself: only after the owner has been away a while, never twice in a short stretch, never over the owner's switch. */
class AutoUpdateLogicTest {
    private val min = 60_000L
    private val hour = 60 * min
    private val now = 100 * hour

    private fun wait(allowed: Boolean = true, visible: Boolean = false, hiddenSince: Long = now - 30 * min, lastAt: Long = 0, urgent: Boolean = false) =
        UpdateLogic.autoWait(allowed, visible, hiddenSince, now, lastAt, urgent)

    @Test fun anOwnerAwayForAWhileLetsItGo() {
        assertNull(wait())
    }

    @Test fun theSwitchOffOrTheSignedSwitchOffMeansNever() {
        assertEquals(AutoWait.Off, wait(allowed = false))
        assertEquals(AutoWait.Off, wait(allowed = false, visible = true))
    }

    @Test fun neverWhileTheAppIsInFront() {
        assertEquals(AutoWait.InUse, wait(visible = true))
    }

    @Test fun justSwitchingAwayIsNotBeingAway() {
        assertEquals(AutoWait.JustLeft, wait(hiddenSince = now - 9 * min))
        assertNull(wait(hiddenSince = now - 10 * min))
    }

    @Test fun twoSelfMadeInstallsAreSixHoursApartUnlessTheBuildIsUrgent() {
        assertEquals(AutoWait.TooSoon, wait(lastAt = now - 5 * hour))
        assertNull(wait(lastAt = now - 6 * hour))
        assertNull(wait(lastAt = now - 1 * hour, urgent = true))
    }

    @Test fun aClockSetBackNeverBlocks() {
        assertNull(wait(lastAt = now + 3 * hour))
        assertNull(wait(hiddenSince = now + 3 * hour))
    }

    @Test fun theRetryWaitsExactlyAsLongAsTheWaitDoes() {
        assertEquals(0L, UpdateLogic.autoRetryIn(null, 0, now, 0))
        assertEquals(0L, UpdateLogic.autoRetryIn(AutoWait.InUse, 0, now, 0))
        assertEquals(4 * min, UpdateLogic.autoRetryIn(AutoWait.JustLeft, now - 6 * min, now, 0))
        assertEquals(1 * hour, UpdateLogic.autoRetryIn(AutoWait.TooSoon, 0, now, now - 5 * hour))
    }

    @Test fun anUpdateDownloadsByItselfOnAnyNetworkButRoaming() {
        for (n in listOf(NetKind.Free, NetKind.Mobile, NetKind.PaidWifi, NetKind.UnknownWifi)) assertTrue(n.name, UpdateLogic.autoDownloadOk(n))
        for (n in listOf(NetKind.None, NetKind.Roaming)) assertFalse(n.name, UpdateLogic.autoDownloadOk(n))
        assertTrue(UpdateLogic.autoDownloadOk(NetKind.Free, askAnyNetwork = true))
        assertFalse(UpdateLogic.autoDownloadOk(NetKind.Mobile, askAnyNetwork = true))
    }

    @Test fun theSignedManifestMayTurnItOffAndDefaultsToOn() {
        UpdateLogic.repo = "example/hq"
        val sha = "a".repeat(64)
        val url = "${UpdateLogic.APK_URL_PREFIX}v1/agent-hq-android.apk"
        fun json(switches: String) = """{"version":"1","versionCode":1,"url":"$url","sha256":"$sha","minSdk":26$switches}"""
        assertTrue(UpdateLogic.parse(json(""))!!.switches.autoInstall)
        assertFalse(UpdateLogic.parse(json(""","switches":{"autoInstall":false}"""))!!.switches.autoInstall)
    }

    @Test fun theComeBackPopUpIsOnlyForAnInstallStartedInTheAppJustNow() {
        assertTrue(UpdateLogic.reopenDue(now - 5 * min, now))
        assertTrue(UpdateLogic.reopenDue(now - 15 * min, now))
        assertFalse(UpdateLogic.reopenDue(now - 16 * min, now))
        assertFalse(UpdateLogic.reopenDue(0, now))
        assertFalse(UpdateLogic.reopenDue(now + min, now))
    }
}
