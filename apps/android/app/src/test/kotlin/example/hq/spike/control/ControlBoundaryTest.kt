package example.hq.spike.control

import java.io.File
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The control foundation moves ids and codes, never what is on the phone's screen or in its notifications
 * (docs/security/PHONE_CONTROL.md). It may reach HQ only to write the audit note. A new import that crosses either line fails here.
 */
class ControlBoundaryTest {
    private fun sources(): List<File> {
        var dir: File? = File(".").canonicalFile
        while (dir != null) {
            val c = File(dir, "src/main/kotlin/example/hq/spike/control")
            if (c.isDirectory) return c.listFiles { f -> f.extension == "kt" }!!.toList()
            dir = dir.parentFile
        }
        error("control sources not found")
    }

    private fun imports(f: File) = f.readLines().filter { it.startsWith("import ") }.map { it.removePrefix("import ").trim() }

    @Test fun controlNeverImportsWhatReadsTheScreenNotificationsOrUsage() {
        val banned = listOf("NotificationListenerService", "StatusBarNotification", "UsageStatsManager", "UsageEvents", "AccessibilityService", "AccessibilityEvent", "voice.ScreenContext", "AssistStructure")
        val found = sources().flatMap { f -> imports(f).filter { i -> banned.any { i.contains(it) } }.map { "${f.name}: $it" } }
        assertTrue(found.joinToString("\n"), found.isEmpty())
    }

    @Test fun controlReachesHqOnlyThroughTheAuditNoteCalls() {
        val allowed = setOf(
            "example.hq.spike.data.HqClient", "example.hq.spike.data.NoteNotFound", "example.hq.spike.data.createNote",
            "example.hq.spike.data.note", "example.hq.spike.data.saveNote", "example.hq.spike.data.HqServices",
        )
        val found = sources().flatMap { f -> imports(f).filter { it.startsWith("example.hq.spike.data.") && it !in allowed }.map { "${f.name}: $it" } }
        assertTrue(found.joinToString("\n"), found.isEmpty())
    }

    @Test fun nothingInControlOpensANetworkSocketItself() {
        val found = sources().filter { f -> f.readText().let { "okhttp3" in it || "java.net.URL" in it || "HttpURLConnection" in it } }.map { it.name }
        assertTrue(found.toString(), found.isEmpty())
    }
}
