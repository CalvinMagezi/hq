package example.hq.spike.usage

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * App use is read on the phone and shown on the phone (docs/security/PHONE_CONTROL.md, docs/security/ADOPTION_DATA.md). It never
 * goes to HQ, a model, a server, a log or a file of its own. A new import that crosses a line fails the build, like
 * `crates/hq-tools/tests/adoption_stays_local.rs` does for the server's own adoption data.
 */
class UsageBoundaryTest {
    private fun sources(): List<File> {
        var dir: File? = File(".").canonicalFile
        while (dir != null) {
            val c = File(dir, "src/main/kotlin/example/hq/spike/usage")
            if (c.isDirectory) return c.listFiles { f -> f.extension == "kt" }!!.toList()
            dir = dir.parentFile
        }
        error("usage sources not found")
    }

    private fun imports(f: File) = f.readLines().filter { it.startsWith("import ") }.map { it.removePrefix("import ").trim() }

    @Test fun usageNeverReachesHqOrTheNetwork() {
        val found = sources().flatMap { f ->
            imports(f).filter {
                it.startsWith("example.hq.spike.data.") || it.startsWith("example.hq.spike.bridge") || it.startsWith("example.hq.spike.capture") ||
                    it.contains("okhttp3") || it.startsWith("java.net.") || it.startsWith("android.net.http") || it.startsWith("android.net.ConnectivityManager")
            }.map { "${f.name}: $it" }
        }
        assertTrue(found.joinToString("\n"), found.isEmpty())
    }

    @Test fun usageNeverLogsOrWritesAFileOfItsOwn() {
        val banned = listOf("android.util.Log", "java.io.File", "java.nio.file", "android.database.sqlite", "androidx.datastore", "androidx.room")
        val found = sources().flatMap { f -> imports(f).filter { i -> banned.any { i.startsWith(it) } }.map { "${f.name}: $it" } }
        assertTrue(found.joinToString("\n"), found.isEmpty())
        val text = sources().filter { it.name != "UsagePrefs.kt" }.joinToString("\n") { it.readText() }
        assertTrue("println or Log. in the usage package", !Regex("\\bprintln\\(|\\bLog\\.").containsMatchIn(text))
        assertTrue("openFileOutput or getSharedPreferences outside UsagePrefs", !Regex("openFileOutput|getSharedPreferences|filesDir|cacheDir").containsMatchIn(text))
    }

    @Test fun theOnlyThingKeptIsHowFarBackALookGoes() {
        val prefs = sources().first { it.name == "UsagePrefs.kt" }.readText()
        assertEquals(listOf("\"window\""), Regex("\"[a-z_]+\"").findAll(prefs).map { it.value }.filter { it != "\"usage_view\"" }.toList())
    }

    @Test fun usageNeverFeedsTheModelOrTheServerState() {
        // The HQ state the server and the launcher read carries no usage, and the control audit has nowhere to put it.
        val banned = listOf("example.hq.spike.home.HqState", "example.hq.spike.control.AuditLine", "example.hq.spike.control.ControlAudit")
        val found = sources().flatMap { f -> imports(f).filter { i -> banned.any { i.startsWith(it) } }.map { "${f.name}: $it" } }
        assertTrue(found.joinToString("\n"), found.isEmpty())
    }
}
