package example.hq.spike.ui.settings

import example.hq.spike.testing.testWords
import java.time.Instant
import java.time.ZoneOffset
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class MachineWordsTest {
    private val body = JSONObject(
        """{"machines":[
        {"id":"this-device","name":"this phone","this_hq":true,"default":false,"status":"ok","version":"1.0.0","battery_percent":80,"on_charger":true,"network":"wifi","os":"Android 14","problems":[]},
        {"id":"laptop","name":"laptop","this_hq":false,"default":true,"status":"ok","model":"MacBook Air","chip":"Apple M2","cpus":8,"memory_bytes":17179869184,"os":"macOS 15.5","disk_free_bytes":76235669504,"disk_total_bytes":263066746880,"battery_percent":54,"on_charger":false,"version":"1.0.0","programs":["claude","git","codex"],"problems":[],"access":"full"},
        {"id":"old-pc","name":"old-pc","status":"offline","last_seen":null,"model":null,"problems":[],"access":"limited"},
        {"id":"ghost","name":"ghost","status":"not_reported","problems":[]}
        ]}""",
    )
    private val cards = MachineWords.cards(testWords(), body, Instant.ofEpochSecond(1_800_000_000), ZoneOffset.UTC)

    @Test fun aComputerSaysWhatItIsAndHowItIsDoing() {
        val laptop = cards[1]
        assertEquals("laptop" to "Default", laptop.name to laptop.tag)
        assertEquals("On", laptop.status)
        assertEquals(
            listOf("MacBook Air · Apple M2 · 8 cores · 16 GB memory", "macOS 15.5", "71 GB free of 245 GB · Battery 54%", "HQ 1.0.0 · Agents: claude, codex"),
            laptop.details,
        )
    }

    @Test fun thePhoneHqRunsOnIsNamedSo() {
        assertEquals("This phone" to "HQ runs here", cards[0].name to cards[0].tag)
        assertEquals(listOf("Android 14", "Battery 80%, charging · Wi-Fi", "HQ 1.0.0"), cards[0].details)
    }

    @Test fun aSilentMachineHasNoInventedLines() {
        assertEquals("Not answering.", cards[2].status)
        assertTrue(cards[2].details.isEmpty() && cards[2].warnings.isEmpty())
        assertNull(cards[2].tag)
    }

    @Test fun aPairingThatNeverAnsweredSaysWhereToRemoveIt() {
        assertEquals("Never answered.", cards[3].status)
        assertEquals(listOf("If this is an old pairing, remove it under Paired devices."), cards[3].warnings)
    }

    @Test fun onlyAPairedComputerHasAnAccessToChange() {
        assertEquals(listOf(null, true, false, null), cards.map { it.fullAccess })
    }

    @Test fun anHqWithoutTheListGivesNoCards() {
        assertTrue(MachineWords.cards(testWords(), null).isEmpty())
    }
}
