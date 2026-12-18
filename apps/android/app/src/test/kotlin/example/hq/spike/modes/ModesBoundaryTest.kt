package example.hq.spike.modes

import java.io.File
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Modes change a few settings and read the calendar's times. They never read notifications, app use or the screen, and they
 * never reach HQ (docs/security/PHONE_CONTROL.md). A new import that crosses a line fails here.
 */
class ModesBoundaryTest {
    private fun sources(): List<File> {
        var dir: File? = File(".").canonicalFile
        while (dir != null) {
            val c = File(dir, "src/main/kotlin/example/hq/spike/modes")
            if (c.isDirectory) return c.listFiles { f -> f.extension == "kt" }!!.toList()
            dir = dir.parentFile
        }
        error("modes sources not found")
    }

    private fun imports(f: File) = f.readLines().filter { it.startsWith("import ") }.map { it.removePrefix("import ").trim() }

    @Test fun modesNeverImportWhatReadsTheScreenNotificationsOrUsage() {
        val banned = listOf("NotificationListenerService", "StatusBarNotification", "UsageStatsManager", "UsageEvents", "AccessibilityService", "AccessibilityEvent", "voice.ScreenContext", "AssistStructure", "example.hq.spike.usage")
        val found = sources().flatMap { f -> imports(f).filter { i -> banned.any { i.contains(it) } }.map { "${f.name}: $it" } }
        assertTrue(found.joinToString("\n"), found.isEmpty())
    }

    @Test fun modesNeverReachHqOrTheNetwork() {
        val found = sources().flatMap { f ->
            imports(f).filter { it.startsWith("example.hq.spike.data.") || it.startsWith("example.hq.spike.bridge") || it.contains("okhttp3") || it.startsWith("java.net.") }.map { "${f.name}: $it" }
        }
        assertTrue(found.joinToString("\n"), found.isEmpty())
    }

    @Test fun theCalendarIsReadOnlyForTimes() {
        // The slot holds an id, two times and a flag. It has no field a title, place or person could sit in: nothing but numbers and one boolean.
        val fields = Slot::class.java.declaredFields.filter { !it.isSynthetic && !java.lang.reflect.Modifier.isStatic(it.modifiers) }
        val types = fields.map { it.type }
        assertTrue(types.toString(), types.all { it == Long::class.javaPrimitiveType || it == Boolean::class.javaPrimitiveType })
        assertTrue(types.toString(), types.size == 4)
    }
}
