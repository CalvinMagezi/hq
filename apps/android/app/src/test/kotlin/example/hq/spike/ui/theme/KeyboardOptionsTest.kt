package example.hq.spike.ui.theme

import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The chat box once opened in lower case because Compose's own default asks the keyboard for no capitals and
 * nobody said otherwise. These tests keep every text field in the app naming the keyboard it wants.
 */
class KeyboardOptionsTest {
    /** One text field call in the app's source: where it is and what it says. */
    private class Field(val file: String, val line: Int, val call: String)

    private val fieldCall = Regex("(?<![A-Za-z.])(?:androidx\\.compose\\.(?:foundation\\.text|material3)\\.)?(BasicTextField|OutlinedTextField|TextField)\\(")

    private fun withoutComments(text: String): String {
        val noBlocks = text.replace(Regex("/\\*[\\s\\S]*?\\*/")) { m -> m.value.filter { it == '\n' } }
        return noBlocks.lines().joinToString("\n") { it.replace(Regex("(^|\\s)//.*$"), "$1") }
    }

    private fun fields(): List<Field> = File("src/main").walkTopDown().filter { it.isFile && it.extension == "kt" }.flatMap { f ->
        val s = withoutComments(f.readText())
        fieldCall.findAll(s).filterNot { s.substring(maxOf(0, it.range.first - 4), it.range.first) == "fun " }.map { m ->
            var depth = 1
            var i = m.range.last + 1
            while (depth > 0 && i < s.length) {
                when (s[i]) { '(' -> depth++; ')' -> depth-- }
                i++
            }
            Field(f.path.replace('\\', '/'), s.substring(0, m.range.first).count { it == '\n' } + 1, s.substring(m.range.first, i))
        }
    }.toList()

    private fun at(file: String): List<Field> = fields().filter { it.file.endsWith(file) }

    @Test fun theScanFindsTheFields() {
        assertTrue("the scan found only ${fields().size} fields", fields().size > 40)
    }

    @Test fun everyTextFieldNamesItsKeyboard() {
        val bare = fields().filterNot { "HqKeyboard." in it.call }.map { "${it.file}:${it.line}" }
        assertTrue("These text fields do not name a keyboard (use HqKeyboard.Sentences for anything typed as prose):\n" + bare.joinToString("\n"), bare.isEmpty())
    }

    @Test fun theChatBoxAndEveryProseFieldStartsWithACapital() {
        val prose = listOf(
            "ui/chat/Composer.kt", "ui/notes/NoteAskDock.kt", "ui/notes/NotesPages.kt", "ui/helpers/HelperPages.kt", "ui/tasks/TaskSheets.kt",
            "ui/settings/RemindersPage.kt", "ui/notes/CommentsDialog.kt", "capture/CaptureActivity.kt", "share/ShareActivity.kt", "voice/VoiceActivity.kt",
        )
        for (file in prose) {
            val calls = at(file)
            assertTrue("$file has no text field to check", calls.isNotEmpty())
            assertTrue("$file has a text field that is not Sentences:\n" + calls.filter { "HqKeyboard.Sentences" !in it.call && "HqKeyboard.Search" !in it.call && "HqKeyboard.Plain" !in it.call }.joinToString { "${it.line}" }, calls.any { "HqKeyboard.Sentences" in it.call })
        }
        assertTrue(at("ui/chat/Composer.kt").all { "HqKeyboard.Sentences" in it.call })
        assertTrue(at("ui/notes/NoteAskDock.kt").all { "HqKeyboard.Sentences" in it.call })
    }

    @Test fun everySearchFieldSaysSearchAndPutsTheKeyboardAway() {
        val search = fields().filter { "HqKeyboard.Search" in it.call }
        assertTrue(search.size >= 7)
        for (f in search) assertTrue("${f.file}:${f.line} has Search without keyboardActions", "keyboardActions" in f.call)
        assertTrue(at("ui/search/SearchScreen.kt").all { "HqKeyboard.Search" in it.call })
    }

    @Test fun secretsAreFlaggedAsPasswords() {
        for (file in listOf("ui/firstrun/FirstRunParts.kt")) assertTrue(at(file).any { "HqKeyboard.Secret" in it.call })
        assertTrue(at("ui/settings/SettingsScreens.kt").count { "HqKeyboard.Secret" in it.call } >= 2)
    }

    @Test fun presetsAskForWhatTheyAreNamedFor() {
        with(HqKeyboard.Sentences) {
            assertEquals(KeyboardCapitalization.Sentences, capitalization)
            assertEquals(true, autoCorrectEnabled)
            assertEquals(KeyboardType.Text, keyboardType)
        }
        with(HqKeyboard.Search) {
            assertEquals(KeyboardCapitalization.None, capitalization)
            assertEquals(false, autoCorrectEnabled)
            assertEquals(ImeAction.Search, imeAction)
        }
        assertEquals(KeyboardCapitalization.None, HqKeyboard.Plain.capitalization)
        assertEquals(false, HqKeyboard.Plain.autoCorrectEnabled)
        assertEquals(KeyboardCapitalization.Characters, HqKeyboard.Code.capitalization)
        assertEquals(KeyboardType.Uri, HqKeyboard.Address.keyboardType)
        assertEquals(KeyboardType.Password, HqKeyboard.Secret.keyboardType)
        assertEquals(KeyboardType.Number, HqKeyboard.Number.keyboardType)
        assertFalse(HqKeyboard.Secret.autoCorrectEnabled == true)
        assertEquals(KeyboardCapitalization.Sentences, HqKeyboard.Sentences.copy(imeAction = ImeAction.Send).capitalization)
    }
}
