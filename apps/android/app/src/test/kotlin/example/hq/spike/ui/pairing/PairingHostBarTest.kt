package example.hq.spike.ui.pairing

import example.hq.spike.bridge.FollowState
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PairingHostBarTest {
    @Test fun omitsOuterTopBarWhenWebHostScreenDrawsItsOwn() {
        assertFalse(showsOuterTopBar(PairingScreen.Approve, FollowState.Idle))
        assertFalse(showsOuterTopBar(PairingScreen.Follow, FollowState.Showing(id = "peer-1", port = 8080)))
    }

    @Test fun keepsOuterTopBarForNonShowingFollowStatesAndOtherScreens() {
        assertTrue(showsOuterTopBar(PairingScreen.Follow, FollowState.Idle))
        assertTrue(showsOuterTopBar(PairingScreen.Follow, FollowState.Asking(id = "peer-1")))
        assertTrue(showsOuterTopBar(PairingScreen.Follow, FollowState.Failed("unreachable")))

        val showing = FollowState.Showing(id = "peer-1", port = 8080)
        for (screen in PairingScreen.entries) {
            if (screen == PairingScreen.Approve || screen == PairingScreen.Follow) continue
            assertTrue("Expected outer TopBar on $screen", showsOuterTopBar(screen, FollowState.Idle))
            assertTrue("Expected outer TopBar on $screen even while following", showsOuterTopBar(screen, showing))
        }
    }
}
