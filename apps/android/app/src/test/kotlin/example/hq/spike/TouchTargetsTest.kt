package example.hq.spike

import java.io.File
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Everything a thumb can press is at least 48 dp tall, the size Android's own accessibility guidance asks for and the one the
 * A32's screen needs. This reads the source for the two ways a smaller one gets in: a minimum height under 48 dp on a pressable
 * line, and a fixed square under 48 dp that is also clickable. A pill that looks smaller can still draw its border inside a 48 dp
 * box; the height rule is about what can be pressed.
 */
class TouchTargetsTest {
    private val pressable = Regex("clickable|selectable|TextButton|IconButton|OutlineButton")
    private val minHeight = Regex("heightIn\\(min = (\\d+)\\.dp\\)")
    private val smallSquare = Regex("\\.size\\((\\d+)\\.dp\\)\\.clickable")

    private fun sources() = File("src/main").walkTopDown().filter { it.isFile && it.extension == "kt" }

    @Test fun nothingPressableIsShorterThan48dp() {
        val found = sources().flatMap { f ->
            f.readLines().mapIndexedNotNull { i, line ->
                val low = pressable.containsMatchIn(line) && minHeight.findAll(line).any { it.groupValues[1].toInt() < 48 }
                val square = smallSquare.findAll(line).any { it.groupValues[1].toInt() < 48 }
                if (low || square) "${f.name}:${i + 1}: ${line.trim().take(110)}" else null
            }
        }.toList()
        assertTrue("Under 48 dp:\n" + found.joinToString("\n"), found.isEmpty())
    }
}
