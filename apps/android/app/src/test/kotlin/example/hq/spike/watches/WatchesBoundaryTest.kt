package example.hq.spike.watches

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Message and notification words are matched on the phone and stay there (docs/WATCHERS.md). The files that see the words cannot
 * reach HQ or the network, and the file that talks to HQ never sees them: it is handed a watch's key and sends nothing else.
 */
class WatchesBoundaryTest {
    private fun root(): File {
        var dir: File? = File(".").canonicalFile
        while (dir != null) {
            val c = File(dir, "src/main/kotlin/example/hq/spike/watches")
            if (c.isDirectory) return c
            dir = dir.parentFile
        }
        error("main sources not found")
    }

    private fun code(name: String) = File(root(), name).readLines()
        .filterNot { it.trim().startsWith("*") || it.trim().startsWith("/*") || it.trim().startsWith("//") }.joinToString("\n")

    @Test fun theFilesThatSeeWordsCannotReachHqOrTheNetwork() {
        val banned = listOf("HqServices", "HqClient", "ServerHq", "java.net", "okhttp", "example.hq.spike.data", "Watches.", "Socket(", "Log.", "println")
        val found = listOf("MessageWatch.kt", "WatchNotices.kt", "WatchRules.kt", "WatchStore.kt").flatMap { name ->
            val text = code(name)
            banned.filter { it in text }.map { "$name: $it" }
        }
        assertTrue(found.joinToString("\n"), found.isEmpty())
    }

    @Test fun theFileThatTalksToHqSeesNoWordsAndSendsNoneOfItsOwn() {
        val text = code("Watches.kt")
        // It never reads a message or a notification, and the only body it posts is an empty one.
        val banned = listOf("content://sms/inbox", "Telephony", "NotifTap", "EXTRA_TEXT", ".put(")
        assertEquals(emptyList<String>(), banned.filter { it in text })
    }

    @Test fun onlyTheMatcherReadsTheInbox() {
        val readers = root().listFiles().orEmpty().filter { "content://sms/inbox" in it.readText() }.map { it.name }
        assertEquals(listOf("MessageWatch.kt"), readers)
    }
}
