package example.hq.spike.bridge

import java.io.File
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** The live copy of a shown HQ, as the engine leaves it (crates/hq-backup/src/mirror). */
class LiveCopyTest {
    private val hub = "ab".repeat(32)

    private fun home(of: String? = hub, asOf: String? = "5000000"): File {
        val home = Files.createTempDirectory("hqhome").toFile().apply { deleteOnExit() }
        val dir = File(home, "standby-copy").apply { mkdirs() }
        if (of != null) File(dir, "hub").writeText(of)
        if (asOf != null) File(dir, "as-of").writeText(asOf)
        return home
    }

    private fun backup(home: File, modifiedMs: Long) {
        val dir = File(home, "warm").apply { mkdirs() }
        File(dir, "a.hqbak").apply { writeText("sealed") }.setLastModified(modifiedMs)
    }

    @Test fun lettingADeviceKeepACopyIsAskedOfHqAndShownFromItsAnswer() {
        val sent = org.json.JSONObject(BridgeWire.standbyAllow(hub, true))
        assertEquals("standby_allow", sent.getString("cmd"))
        val listed = BridgeWire.parse("""{"event":"peers","peers":[{"id":"$hub","name":"Note","paired_at":1,"keeps_copy":true}]}""") as BridgeEvent.Peers
        assertEquals(true, listed.peers.single().keepsCopy)
        val after = BridgeReducer.reduce(BridgeState(peers = listed.peers), BridgeEvent.StandbyAllowed(hub, false, true), 0)
        assertEquals(false, after.peers?.single()?.keepsCopy)
    }

    @Test fun aWholeCopyOfTheShownPhoneIsUsed() {
        assertEquals(5_000_000L, Takeover.liveAt(home(), hub))
        assertEquals(5_000_000L, Takeover.liveAt(home(), hub.uppercase()))
    }

    @Test fun nothingWholeOrOfAnotherPhoneIsNot() {
        assertNull(Takeover.liveAt(home(asOf = null), hub))
        assertNull(Takeover.liveAt(home(of = null), hub))
        assertNull(Takeover.liveAt(home(of = "cd".repeat(32)), hub))
        assertNull(Takeover.liveAt(home(), null))
    }

    @Test fun aNewerBackupWinsOverAnOlderLiveCopy() {
        val older = home()
        backup(older, 6_000_000L)
        assertNull(Takeover.liveAt(older, hub))
        val newer = home()
        backup(newer, 4_000_000L)
        assertEquals(5_000_000L, Takeover.liveAt(newer, hub))
    }
}
