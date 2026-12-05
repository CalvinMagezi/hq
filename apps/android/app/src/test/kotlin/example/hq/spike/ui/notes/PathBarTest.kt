package example.hq.spike.ui.notes

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import example.hq.spike.ui.chat.NoteSheet
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/** The path bar: each name opens its folder, a long path folds its middle behind dots, and the down arrow opens the sheet. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w390dp-h844dp-xxhdpi")
class PathBarTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()

    @org.junit.Before fun english() = java.util.Locale.setDefault(java.util.Locale.ENGLISH)

    @Test fun everyNameOnANotePageOpensItsFolder() {
        val opened = mutableListOf<String>()
        rule.setContent { HqTheme { PathBar("Notebooks/Projects/Agent-HQ", lastIsCurrent = false, onOpen = { opened += it }, onSheet = {}) } }
        rule.onNodeWithContentDescription("Open folder Vault").performClick()
        rule.onNodeWithContentDescription("Open folder Projects").performClick()
        rule.onNodeWithContentDescription("Open folder Agent-HQ").performClick()
        assertEquals(listOf("Notebooks", "Notebooks/Projects", "Notebooks/Projects/Agent-HQ"), opened)
    }

    @Test fun theLastNameOnAFolderPageIsThePageItselfAndOpensNothing() {
        val opened = mutableListOf<String>()
        rule.setContent { HqTheme { PathBar("Notebooks/Projects/Agent-HQ", lastIsCurrent = true, onOpen = { opened += it }, onSheet = {}) } }
        rule.onNodeWithContentDescription("Agent-HQ, the folder you are in").performClick()
        assertTrue(opened.isEmpty())
    }

    @Test fun aLongPathFoldsTheMiddleBehindDotsAndTheDotsListIt() {
        val opened = mutableListOf<String>()
        rule.setContent { HqTheme { PathBar("Notebooks/Projects/Chamuka/Design/Boards/Phone", lastIsCurrent = true, onOpen = { opened += it }, onSheet = {}) } }
        rule.onNodeWithContentDescription("Open folder Vault").assertIsDisplayed()
        assertEquals(0, rule.onAllNodesWithText("Chamuka").fetchSemanticsNodes().size)
        rule.onNodeWithContentDescription("Folders in between").performClick()
        rule.onNodeWithText("Chamuka").performClick()
        assertEquals(listOf("Notebooks/Projects/Chamuka"), opened)
    }

    @Test fun theDownArrowAsksForTheSheet() {
        var asked = 0
        rule.setContent { HqTheme { PathBar("Notebooks/Projects", lastIsCurrent = true, onOpen = {}, onSheet = { asked++ }) } }
        rule.onNodeWithContentDescription("Where this is, and other folders").performClick()
        assertEquals(1, asked)
    }

    @Test fun theSheetListsTheChainTheNeighboursAndMovesANote() {
        var moving = 0
        var opened: String? = null
        val note = NoteSheet("Notebooks/Projects/Agent-HQ/Plan.md", "Plan", "Projects › Agent-HQ", "x", truncated = false, savedAge = null)
        val counts = mapOf("Notebooks" to 30, "Notebooks/Projects" to 20, "Notebooks/Projects/Agent-HQ" to 12, "Notebooks/Projects/Chamuka" to 8)
        rule.setContent {
            HqTheme { PathSheet(PathSheetView(counts = counts), "Notebooks/Projects/Agent-HQ", note, NotesActions(onMoveStart = { moving++ }, onOpenFolder = { opened = it })) }
        }
        rule.onNodeWithText("Chamuka").assertIsDisplayed()
        rule.onNodeWithText("Chamuka").performClick()
        assertEquals("Notebooks/Projects/Chamuka", opened)
        rule.onNodeWithText("Move this note").performClick()
        assertEquals(1, moving)
    }

    @Test fun movingAskedAboutLinksBeforeItMoves() {
        var confirmed = 0
        val note = NoteSheet("Notebooks/Projects/Plan.md", "Plan", "Projects", "x", truncated = false, savedAge = null)
        val view = PathSheetView(counts = mapOf("Notebooks" to 3), moving = true, pick = MovePick("Notebooks/Inbox", referrers = 2))
        rule.setContent { HqTheme { PathSheet(view, "Notebooks/Projects", note, NotesActions(onMoveConfirm = { confirmed++ })) } }
        rule.onNodeWithText("Move Plan to Inbox?").assertIsDisplayed()
        rule.onNodeWithText("2 notes link to it. Their links will follow.").assertIsDisplayed()
        rule.onNodeWithText("Move").performClick()
        assertEquals(1, confirmed)
    }
}
