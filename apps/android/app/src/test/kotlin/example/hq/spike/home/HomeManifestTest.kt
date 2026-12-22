package example.hq.spike.home

import java.io.File
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class HomeManifestTest {
    @Test fun approvalReceiverUsesTheSeparateWritePermissionAndProvidersKeepReadState() {
        val manifest = File("src/main/AndroidManifest.xml").readText()
        assertTrue(
            manifest.contains(
                "<permission android:name=\"\${applicationId}.permission.APPROVE_REQUEST\" android:protectionLevel=\"signature\"/>",
            ),
        )
        val receiver = Regex("""<receiver[^>]*\.home\.ApprovalActionReceiver[^>]*>""").find(manifest)?.value
            ?: error("ApprovalActionReceiver is missing from the manifest")
        assertTrue(receiver.contains("android:permission=\"\${applicationId}.permission.APPROVE_REQUEST\""))
        assertFalse(receiver.contains("READ_STATE"))
        val stop = Regex("""<receiver[^>]*\.control\.HomeStopReceiver[^>]*>""").find(manifest)?.value
            ?: error("HomeStopReceiver is missing from the manifest")
        assertTrue(stop.contains("android:permission=\"\${applicationId}.permission.APPROVE_REQUEST\""))
        for (provider in listOf(".home.HqStateProvider", ".usage.UsageProvider", ".notifs.NotifProvider")) {
            val line = manifest.lineSequence().first { it.contains(provider) }
            assertTrue(provider, line.contains("android:readPermission=\"\${applicationId}.permission.READ_STATE\""))
        }
    }
}
