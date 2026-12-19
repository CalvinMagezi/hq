package online.agenthq.home

import java.io.File
import org.junit.Assert.assertTrue
import org.junit.Test

class HomeManifestTest {
    @Test fun homeHoldsBothReadStateAndTheSeparateApprovalPermission() {
        val manifest = File("src/main/AndroidManifest.xml").readText()
        assertTrue(manifest.contains("""<uses-permission android:name="online.agenthq.app.permission.READ_STATE"/>"""))
        assertTrue(manifest.contains("""<uses-permission android:name="online.agenthq.app.permission.APPROVE_REQUEST"/>"""))
    }
}
