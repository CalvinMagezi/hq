package example.hq.spike

import java.io.File
import javax.xml.parsers.DocumentBuilderFactory
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** The backup rules: the cloud takes nothing, a phone-to-phone copy takes the vault only (not the saved copy, the outbox, keys or the bridge key), and leaves the keys HQ keeps inside the vault behind. */
class DataExtractionRulesTest {
    private val doc = DocumentBuilderFactory.newInstance().newDocumentBuilder().parse(File("src/main/res/xml/data_extraction_rules.xml"))

    private fun rules(section: String, tag: String) = (doc.getElementsByTagName(section).item(0) as org.w3c.dom.Element)
        .getElementsByTagName(tag).let { l -> (0 until l.length).map { (l.item(it) as org.w3c.dom.Element).let { e -> e.getAttribute("domain") to e.getAttribute("path") } } }

    @Test fun cloudBackupExcludesEveryDomainAndIncludesNothing() {
        assertEquals(listOf("root", "file", "database", "sharedpref", "external"), rules("cloud-backup", "exclude").map { it.first })
        assertTrue(rules("cloud-backup", "exclude").all { it.second == "." })
        assertTrue(rules("cloud-backup", "include").isEmpty())
    }

    @Test fun deviceTransferTakesOnlyTheVaultFolder() {
        assertEquals(listOf("file" to "hqhome/.vault"), rules("device-transfer", "include"))
        // Exactly the keys inside the vault: the claude.ai connector's TLS keys and the web push signing key.
        assertEquals(
            listOf("file" to "hqhome/.vault/_data/connector_tls", "file" to "hqhome/.vault/_data/web_push_vapid.p8"),
            rules("device-transfer", "exclude"),
        )
    }

    @Test fun openWithHqOffersDocumentsFromContentAddressesOnly() {
        val manifest = File("src/main/AndroidManifest.xml").readText()
        val view = manifest.substringAfter("android:label=\"@string/open_with_label\"").substringBefore("</intent-filter>")
        assertTrue(view.contains("android.intent.action.VIEW"))
        assertTrue(view.contains("android:scheme=\"content\""))
        assertTrue(view.contains("application/pdf"))
        // No http scheme (a web link to a PDF stays in the browser) and no picture, audio or video types.
        assertTrue(!view.contains("\"http") && !view.contains("image/") && !view.contains("audio/") && !view.contains("video/"))
    }

    @Test fun theManifestPointsAtTheRulesAndTurnsOldBackupOff() {
        val manifest = File("src/main/AndroidManifest.xml").readText()
        assertTrue(manifest.contains("@xml/data_extraction_rules"))
        assertTrue(manifest.contains("allowBackup=\"false\"") || manifest.contains("fullBackupContent"))
    }
}
