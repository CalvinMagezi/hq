package example.hq.spike.ui.pairing

import example.hq.spike.bridge.PairRequestNotice
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ComputerLineTest {
    private val link = "hqpair://ticket/" + "a1_B-".repeat(12)

    @Test fun theLineInstallsAndJoinsAndNamesThePhonesRelease() {
        assertEquals(
            "curl -fsSL https://agent-hq.online/install.sh | bash -s -- --at-least 0.9.2-main.1940 --join '$link'",
            ComputerLine.of(link, "0.9.2-main.1940"),
        )
    }

    @Test fun aDevelopmentBuildNamesNoRelease() {
        val plain = "curl -fsSL https://agent-hq.online/install.sh | bash -s -- --join '$link'"
        for (version in listOf(null, "", "0.1.0", "0.9.2-main.7; rm -rf /")) assertEquals(plain, ComputerLine.of(link, version))
    }

    @Test fun theWindowsLineRunsInPowerShell() {
        assertEquals(
            "& ([scriptblock]::Create((irm https://agent-hq.online/install.ps1))) -Join '$link'",
            ComputerLine.of(link, "0.9.2-main.1940", windows = true),
        )
    }

    @Test fun nothingButAPairingLinkGoesInsideTheQuotes() {
        for (bad in listOf("https://example.com", "$link' ; echo hi '", "hqpair://ticket/short")) {
            for (windows in listOf(false, true)) assertNull(bad, ComputerLine.of(bad, null, windows))
        }
    }

    @Test fun theNoticeNamesTheDeviceWithoutItsControlCharacters() {
        assertEquals("“laptop” wants to pair", PairRequestNotice.title(" lap\ntop "))
        assertEquals("“A device” wants to pair", PairRequestNotice.title("  "))
        assertEquals("“" + "x".repeat(40) + "” wants to pair", PairRequestNotice.title("x".repeat(90)))
    }
}
