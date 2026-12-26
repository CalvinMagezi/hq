package example.hq.spike.screen

import java.io.File
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The screen service hands what it sees to hq on this phone and to nothing else (docs/security/PHONE_CONTROL.md): no network
 * connection, no log, no file, no note. A new import or call that crosses that line fails here.
 */
class ScreenBoundaryTest {
    private fun sources(): List<File> {
        var dir: File? = File(".").canonicalFile
        while (dir != null) {
            val c = File(dir, "src/main/kotlin/example/hq/spike/screen")
            if (c.isDirectory) return c.listFiles { f -> f.extension == "kt" }!!.toList()
            dir = dir.parentFile
        }
        error("screen sources not found")
    }

    @Test fun theScreenServiceReachesNoNetworkLogFileOrClient() {
        val banned = listOf(
            "okhttp3", "java.net.", "HttpURLConnection", "android.util.Log", "Log.", "println", "writeText", "writeBytes",
            "FileOutputStream", "FileWriter", "openFileOutput", "example.hq.spike.data.", "SharedPreferences",
        )
        val found = sources().flatMap { f -> banned.filter { it in f.readText() }.map { "${f.name}: $it" } }
        assertTrue(found.joinToString("\n"), found.isEmpty())
    }
}
