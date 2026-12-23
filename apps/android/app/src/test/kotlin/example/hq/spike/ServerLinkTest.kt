package example.hq.spike

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ServerLinkTest {
    @Test fun theSocketAsksOnlyForWhatWaitsAndNeverInTheClear() {
        assertEquals(
            "wss://hq.example.com:8443/ws?only=waiting&ticket=t1",
            ServerLink.socketUrl("https://hq.example.com:8443", "t1"),
        )
    }

    @Test fun onlyTheFramesAboutWhatWaitsAreTaken() {
        assertTrue(ServerLink.isWaiting("""{"type":"inbox:change"}"""))
        assertTrue(ServerLink.isWaiting("""{"pending_approvals_count":1,"type":"notification:badge_count"}"""))
        assertFalse("an older HQ's chat", ServerLink.isWaiting("""{"type":"text","content":"hello"}"""))
        assertFalse("words that quote a frame", ServerLink.isWaiting("""{"type":"text","content":"\"type\":\"inbox:change\""}"""))
    }
}
