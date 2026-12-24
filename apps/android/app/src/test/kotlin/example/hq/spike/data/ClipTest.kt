package example.hq.spike.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.io.File

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class ClipTest {
    @Test fun copiedWordsWithAKeyAreMarkedAndPlainWordsAreNot() {
        val key = "sk-" + "ant-" + "a1B2c3D4".repeat(6)
        val marked = Clip.of("HQ", "The key is $key")
        assertTrue(Clip.sensitive(marked))
        assertEquals("The key is $key", marked.getItemAt(0).text.toString())
        assertFalse(Clip.sensitive(Clip.of("HQ", "Lunch is at one.")))
        assertTrue(Clip.sensitive(Clip.of("HQ pairing link", "hqpair://x", secret = true)))
    }

    /** A copy that skips [Clip] would put a key in the clipboard history unmarked. */
    @Test fun everyCopyGoesThroughClip() {
        val root = File("src/main/kotlin")
        assertTrue(root.isDirectory)
        val direct = root.walkTopDown().filter { it.extension == "kt" && it.name != "Clip.kt" && "ClipData.newPlainText(" in it.readText() }.map { it.name }.toList()
        assertEquals("HelperPages copies one fixed command", listOf("HelperPages.kt"), direct)
    }
}
