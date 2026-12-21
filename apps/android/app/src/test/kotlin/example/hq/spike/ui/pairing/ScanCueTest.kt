package example.hq.spike.ui.pairing

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ScanCueTest {
    @Test fun beforeTheAnswerTheScreenSaysItIsAsking() =
        assertEquals(ScanCue.Asking, ScanCues.of(granted = false, asked = false, cameraFailed = false, waitedLong = false))

    @Test fun aRefusalPointsToSettingsAndPasting() {
        assertEquals(ScanCue.Denied, ScanCues.of(granted = false, asked = true, cameraFailed = false, waitedLong = false))
        assertTrue(PairingWords.CAMERA_NEEDED.contains("settings"))
        assertTrue(PairingWords.CAMERA_NEEDED.contains("paste"))
    }

    @Test fun aCameraThatDidNotStartIsSaidAndCanBeTriedAgain() {
        assertEquals(ScanCue.CameraFailed, ScanCues.of(granted = true, asked = true, cameraFailed = true, waitedLong = false))
        // The wait does not hide the failure behind a hint about holding the phone steady.
        assertEquals(ScanCue.CameraFailed, ScanCues.of(granted = true, asked = true, cameraFailed = true, waitedLong = true))
    }

    @Test fun aLongWithoutAReadOffersAnotherWay() {
        assertEquals(ScanCue.Looking, ScanCues.of(granted = true, asked = false, cameraFailed = false, waitedLong = false))
        assertEquals(ScanCue.NothingRead, ScanCues.of(granted = true, asked = false, cameraFailed = false, waitedLong = true))
        assertTrue(PairingWords.SCAN_SLOW.contains("paste the link"))
    }

    @Test fun theWaitIsShortEnoughToNotice() {
        assertTrue(ScanCues.SLOW_AFTER_MS in 10_000L..20_000L)
    }

    @Test fun theNewSentencesUseNoDashes() {
        listOf(
            PairingWords.CAMERA_NEEDED, PairingWords.CAMERA_FAILED, PairingWords.SCAN_SLOW, PairingWords.CLIPBOARD_EMPTY,
            PairingWords.LINK_USED, PairingWords.LINK_REPEATED,
        ).forEach { assertFalse(it, it.contains('\u2014') || it.contains('\u2013')) }
    }
}
