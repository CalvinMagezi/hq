package example.hq.spike.ui.theme

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** Colours come from apps/tokens/tokens.yaml through Palette.gen.kt, never copied by hand. */
class NoCopiedColoursTest {
    private val literal = Regex("""Color\(\s*0x[0-9A-Fa-f]{6,8}""")

    @Test fun `no Kotlin file in the app, Home or HQ Keys writes a colour in hex`() {
        // Unit tests run in the module's folder, apps/android/app.
        val roots = listOf("src/main", "../home/src/main", "../keys/src/main").map(::File)
        roots.forEach { assertTrue("$it is missing", it.isDirectory) }
        val copied = roots.flatMap { root -> root.walk().filter { it.extension == "kt" && !it.name.endsWith(".gen.kt") }.toList() }
            .filter { literal.containsMatchIn(it.readText()) }
            .map { it.name }
        assertEquals("add the colour to apps/tokens/tokens.yaml and use Palette", emptyList<String>(), copied)
    }
}
