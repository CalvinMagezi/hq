package example.hq.spike.ui.pairing

import example.hq.spike.bridge.BridgePeer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class TakeOverFailedTest {
    private val peer = BridgePeer(id = "a1b2", name = "Phone", pairedAt = 1, lastSeenAt = null, revokedAt = null)
    private val trying = PairingUi(takeOverAsk = peer, takingOver = true, moveStep = "Checking the backup words.")

    @Test fun mistypedWordsLeaveTheDialogOpenWithTheReason() {
        val ui = trying.takeOverFailed("Those words do not open it.", unchanged = true)
        assertEquals(peer, ui.takeOverAsk)
        assertEquals("Those words do not open it.", ui.takeOverError)
        assertEquals(false, ui.takingOver)
        assertNull(ui.line)
    }

    @Test fun aFailureAfterSomethingMovedClosesTheDialogAndSaysSo() {
        val ui = trying.takeOverFailed("That phone turned its HQ down.", unchanged = false)
        assertNull(ui.takeOverAsk)
        assertNull(ui.takeOverError)
        assertEquals("That phone turned its HQ down.", ui.line)
        assertEquals(true, ui.lineIsError)
    }
}
