package example.hq.spike.bridge

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Test

/** Which phone holds HQ after a take-over (crates/hq-cli/src/commands/bridge_moved.rs). */
class MovedTest {
    private val peer = "ab".repeat(32)

    @Test fun theClaimOfAnotherPhoneIsReadWithItsTerm() {
        val e = BridgeWire.parse("""{"event":"hub_moved","peer":"$peer","term":3}""") as BridgeEvent.HubMoved
        assertEquals(peer, e.peer)
        assertEquals(3L, e.term)
        val before = BridgeState(running = true)
        assertEquals(before, BridgeReducer.reduce(before, e, 1L))
    }

    @Test fun steppingAsideSaysWhoHoldsItNow() {
        val line = JSONObject(BridgeWire.hubYield(peer, 3))
        assertEquals("hub_yield", line.getString("cmd"))
        assertEquals(peer, line.getString("peer"))
        assertEquals(3L, line.getLong("term"))
    }

    @Test fun theClaimCommandNamesTheReplacedVaultAndTheOldHub() {
        assertEquals(listOf("hq", "bridge", "take-over", "--from", "/v", "--hub", peer), Takeover.claimArgs("hq", "/v", peer))
        assertEquals(listOf("hq", "bridge", "take-over", "--from", "/v"), Takeover.claimArgs("hq", "/v", null))
        // From the live copy, the old hub is let keep one of this HQ; with no hub there is nobody to let.
        assertEquals(listOf("hq", "bridge", "take-over", "--from", "/v", "--hub", peer, "--keep-copy"), Takeover.claimArgs("hq", "/v", peer, keepCopy = true))
        assertEquals(listOf("hq", "bridge", "take-over", "--from", "/v"), Takeover.claimArgs("hq", "/v", null, keepCopy = true))
        // Only a planned move brings connected apps back without the owner saying so.
        assertEquals(listOf("hq", "bridge", "take-over", "--from", "/v", "--hub", peer, "--planned"), Takeover.claimArgs("hq", "/v", peer, planned = true))
    }
}
