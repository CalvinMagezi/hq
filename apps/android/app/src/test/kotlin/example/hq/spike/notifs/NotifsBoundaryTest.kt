package example.hq.spike.notifs

import java.io.File
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Notification words are read on the phone and shown on the phone, nothing more (docs/security/PHONE_CONTROL.md). This test fails the
 * build when the notifs package can reach the network, HQ, the launcher's state, a log or a file, and when anything that talks to HQ
 * or a model imports the package. A new import that crosses a line fails here, in both directions.
 */
class NotifsBoundaryTest {
    private fun mainRoot(): File {
        var dir: File? = File(".").canonicalFile
        while (dir != null) {
            val c = File(dir, "src/main/kotlin/example/hq/spike")
            if (c.isDirectory) return c
            dir = dir.parentFile
        }
        error("main sources not found")
    }

    private fun kt(dir: File) = dir.walkTopDown().filter { it.isFile && it.extension == "kt" }.toList()
    private fun notifs() = kt(File(mainRoot(), "notifs")).also { assertTrue("notifs sources found", it.size >= 5) }
    private fun imports(f: File) = f.readLines().filter { it.startsWith("import ") }.map { it.removePrefix("import ").trim() }

    @Test fun notifsNeverReachesTheNetworkHqOrTheLaunchersState() {
        val banned = listOf(
            "java.net.", "javax.net.", "okhttp3", "android.net.http", "android.net.ConnectivityManager", "android.net.Network", "androidx.work",
            "example.hq.spike.data.", "example.hq.spike.bridge.", "example.hq.spike.home.", "example.hq.spike.deviceactions.", "example.hq.spike.voice.ScreenText",
            "example.hq.spike.voice.ScreenPicture", "example.hq.spike.voice.VoiceSession", "example.hq.spike.ui.", "kotlinx.coroutines",
        )
        val found = notifs().flatMap { f -> imports(f).filter { i -> banned.any { i.startsWith(it) } }.map { "${f.name}: $it" } }
        assertTrue(found.joinToString("\n"), found.isEmpty())
    }

    @Test fun notifsOnlyUsesTheControlDoorAndTheDenyList() {
        val allowedOwn = setOf(
            "example.hq.spike.control.AuditLine", "example.hq.spike.control.ControlCore", "example.hq.spike.control.PhoneControl", "example.hq.spike.control.Rung",
            "example.hq.spike.voice.ScreenContextRules",
        )
        val found = notifs().flatMap { f -> imports(f).filter { it.startsWith("example.hq.spike.") && !it.startsWith("example.hq.spike.notifs.") && it !in allowedOwn }.map { "${f.name}: $it" } }
        assertTrue(found.joinToString("\n"), found.isEmpty())
    }

    @Test fun notificationWordsAreNeverLoggedWrittenToAFileOrSentOnward() {
        val bad = listOf("android.util.Log", "Log.", "println", "Timber", "java.io.", "kotlin.io.", "openFileOutput", "filesDir", "cacheDir", "ACTION_SEND", "startActivity", "sendBroadcast", "HttpURLConnection", "Socket(")
        val found = notifs().filter { it.name != "NotifMutes.kt" }.flatMap { f ->
            val code = f.readLines().filterNot { it.trim().startsWith("*") || it.trim().startsWith("/*") || it.trim().startsWith("//") }.joinToString("\n")
            bad.filter { it in code }.map { "${f.name}: $it" }
        }
        assertTrue(found.joinToString("\n"), found.isEmpty())
    }

    @Test fun onlyTheMuteListTouchesStorageAndItHoldsPackageNamesOnly() {
        val storage = notifs().filter { f -> f.readText().let { "SharedPreferences" in it || "getSharedPreferences" in it } }.map { it.name }
        assertTrue(storage.toString(), storage == listOf("NotifMutes.kt"))
        assertTrue(!NotifMutes.valid("hello there, a sentence") && !NotifMutes.valid("") && NotifMutes.valid("com.whatsapp"))
    }

    @Test fun nothingThatTalksToHqOrAModelImportsNotifs() {
        // The watches' matcher runs on the phone and cannot reach HQ either (watches/WatchesBoundaryTest).
        val allowed = setOf("ui/settings/ControlCard.kt", "ui/settings/NotifListenerRow.kt", "watches/MessageWatch.kt")
        val root = mainRoot()
        val found = kt(root).filter { !it.relativeTo(root).path.startsWith("notifs") && it.relativeTo(root).path !in allowed }
            .filter { f -> imports(f).any { it.startsWith("example.hq.spike.notifs.") } }.map { it.relativeTo(root).path }
        assertTrue(found.toString(), found.isEmpty())
    }

    @Test fun theControlPackageStillNamesNoListenerAndTheListenerStaysInNotifs() {
        val outside = kt(mainRoot()).filter { "NotificationListenerService" in it.readText() && !it.path.contains("/notifs/") }.map { it.name }
        assertTrue(outside.toString(), outside.isEmpty())
    }

    @Test fun theProviderIsSignatureProtectedAndTheServiceNeedsTheSystemBind() {
        val manifest = File(mainRoot(), "../../../../AndroidManifest.xml").canonicalFile.readText()
        val provider = manifest.lineSequence().first { ".notifs.NotifProvider" in it }
        assertTrue(provider.contains("android:readPermission=\"\${applicationId}.permission.READ_STATE\""))
        assertTrue(provider.contains("android:authorities=\"\${applicationId}.notifs\""))
        val service = manifest.lineSequence().first { ".notifs.HqNotificationListener" in it }
        assertTrue(service.contains("android.permission.BIND_NOTIFICATION_LISTENER_SERVICE"))
    }
}
