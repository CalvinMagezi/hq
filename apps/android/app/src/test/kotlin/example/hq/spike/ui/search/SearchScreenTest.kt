package example.hq.spike.ui.search

import androidx.activity.ComponentActivity
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotFocused
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import example.hq.spike.ui.notes.SearchHit
import example.hq.spike.ui.theme.HqTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], qualifiers = "w360dp-h900dp-xxhdpi")
class SearchScreenTest {
    @get:Rule val rule = createAndroidComposeRule<ComponentActivity>()
    private val hit = SearchHit("Notebooks/Projects/A.md", "Roadmap", "Projects", "the roadmap")

    private fun show(ui: SearchUi, actions: SearchActions = SearchActions(), goes: SearchGoes = SearchGoes({}, {}, {}, {}, {}, {}), stopped: Boolean = false) {
        rule.setContent { HqTheme { SearchScreen(ui, actions, goes, stopped) } }
    }

    @Test fun theScopeChipsShowBeforeAnythingIsTypedAsTabs() {
        var scope: SearchScope? = null
        show(SearchUi(open = true, scope = SearchScope.Notes), SearchActions(onScope = { scope = it }))
        listOf("All", "Vault", "Tasks", "Chats", "Helpers").forEach { rule.onNodeWithText(it).assertIsDisplayed() }
        rule.onNodeWithText("Vault").assertIsSelected()
        rule.onNodeWithText("Tasks").assertIsNotSelected()
        rule.onNodeWithText("Tasks").performClick()
        assertEquals(SearchScope.Tasks, scope)
    }

    @Test fun aSearchBroughtBackStartsWhereTheListWasLeftNotAtTheTop() {
        val notes = (0 until 30).map { SearchHit("Notebooks/Projects/N$it.md", "Note $it", "Projects", "") }
        rule.setContent { HqTheme { SearchScreen(SearchUi(open = true, query = "note", scope = SearchScope.Notes, notes = notes), SearchActions(), SearchGoes({}, {}, {}, {}, {}, {}), stopped = false, scrollAt = 25 to 0) } }
        rule.onNodeWithText("Note 27").assertIsDisplayed()
        rule.onNodeWithText("Note 0").assertDoesNotExist()
    }

    private val many = (0 until 30).map { SearchHit("Notebooks/Projects/N$it.md", "Note $it", "Projects", "") }

    @Test fun otherWordsStartTheListAtItsTopAndTheScrollIsStillRemembered() {
        val ui = mutableStateOf(SearchUi(open = true, query = "note", scope = SearchScope.Notes, notes = many))
        var at = 0 to 0
        rule.setContent { HqTheme { SearchScreen(ui.value, SearchActions(onScrolled = { i, o -> at = i to o }), SearchGoes({}, {}, {}, {}, {}, {}), stopped = false, scrollAt = 25 to 0) } }
        rule.waitForIdle()
        assertTrue("where the list stands is told, at $at", at.first > 10)
        ui.value = ui.value.copy(query = "notes")
        rule.onNodeWithText("Note 0").assertIsDisplayed()
        assertEquals(0, at.first)
    }

    @Test fun theKeyboardComesUpToTypeAndNotOverResults() {
        val ui = mutableStateOf(SearchUi(open = true, query = "note", scope = SearchScope.Notes, notes = many))
        rule.setContent { HqTheme { key(ui.value.query) { SearchScreen(ui.value, SearchActions(), SearchGoes({}, {}, {}, {}, {}, {}), stopped = false) } } }
        rule.onNode(hasSetTextAction()).assertIsNotFocused()
        ui.value = SearchUi(open = true)
        rule.onNode(hasSetTextAction()).assertIsFocused()
    }

    @Test fun theFieldNamesWhereItLooks() {
        show(SearchUi(open = true, scope = SearchScope.Notes))
        rule.onNodeWithText("Search the Vault").assertExists()
    }

    @Test fun askHqShowsOnNotesWhenNotesAreFoundAndAttachesThem() {
        var asked: List<SearchHit>? = null
        show(SearchUi(open = true, query = "road", scope = SearchScope.Notes, notes = listOf(hit)), goes = SearchGoes({}, {}, {}, {}, { asked = it }, {}))
        rule.onNodeWithText("Ask HQ about this note").performClick()
        assertEquals(listOf(hit), asked)
    }

    @Test fun askHqIsNotOnTasks() {
        show(SearchUi(open = true, query = "road", scope = SearchScope.Tasks, notes = listOf(hit)))
        rule.onNodeWithText("Ask HQ about this note").assertDoesNotExist()
    }

    @Test fun aStoppedHqGivesTheFailureLineAndAStartButtonNotNothingMatches() {
        var started = 0
        show(SearchUi(open = true, query = "road", hqDown = true, notesFail = NotesFail.Stopped), goes = SearchGoes({}, {}, {}, {}, {}, { started++ }), stopped = true)
        rule.onNodeWithText("Couldn't search your Vault and chats. HQ has stopped. It will try again when HQ is back.").assertIsDisplayed()
        rule.onNodeWithText("Nothing matches that.").assertDoesNotExist()
        rule.onNodeWithText("Start HQ").performClick()
        assertEquals(1, started)
    }

    @Test fun aSearchHqDidNotAnswerInTimeCanBeTriedAgain() {
        var again: String? = null
        show(SearchUi(open = true, query = "road", notesFail = NotesFail.Timeout), SearchActions(onQuery = { again = it }))
        rule.onNodeWithText("Try again").performClick()
        assertEquals("road", again)
    }

    @Test fun theFirstLookAtChatsHoldsFiveRowsHoweverTheyWereFound() {
        val topic = example.hq.spike.data.TopicHit(example.hq.spike.data.TopicRef("t1", "rent", "Rent"), settled = false, messageCount = 3, matches = 2, lastActivityAt = "", settledAt = null)
        val chats = (1..5).map { example.hq.spike.ui.chat.ChatRow("c$it", "Rent chat $it", "") }
        show(SearchUi(open = true, query = "rent", topics = listOf(topic), chats = chats))
        rule.onNodeWithText("Rent chat 4").assertExists()
        rule.onNodeWithText("Rent chat 5").assertDoesNotExist()
    }

    @Test fun aMessageFoundByWhatItSaysShowsItsSnippetAndOpensAtThatMessage() {
        var opened: String? = null
        val said = example.hq.spike.data.MessageHit(
            "m1", "t1", "Main", true, "user", "2026-12-02T08:00:00Z", "android", false,
            listOf(example.hq.spike.data.SnippetPart("Pay the ", false), example.hq.spike.data.SnippetPart("bursar", true)),
        )
        show(SearchUi(open = true, query = "bursar", scope = SearchScope.Chats, messages = listOf(said)), goes = SearchGoes({}, {}, {}, {}, {}, {}, onMessage = { opened = it.messageId }))
        rule.onNodeWithText("Pay the bursar").assertIsDisplayed()
        rule.onNodeWithText("Pay the bursar").performClick()
        assertEquals("m1", opened)
    }

    @Test fun aScopeWithNoMatchOffersSearchEverything() {
        var scope: SearchScope? = null
        show(SearchUi(open = true, query = "zzz", scope = SearchScope.Helpers), SearchActions(onScope = { scope = it }))
        rule.onNodeWithText("No helpers match that.").assertIsDisplayed()
        rule.onNodeWithText("Search everything").performClick()
        assertEquals(SearchScope.All, scope)
    }

    @Test fun aFolderStartShowsItsChipAndCaptionAndClearingSearchesAllNotes() {
        var folder: String? = "x"
        show(SearchUi(open = true, scope = SearchScope.Notes, folder = "Projects/Agent-HQ"), SearchActions(onFolder = { folder = it }))
        rule.onNodeWithText("In Projects / Agent-HQ").performClick()
        assertEquals(null, folder)
        rule.onNodeWithText("Searching only in Projects / Agent-HQ and the folders inside it.").assertIsDisplayed()
    }

    @Test fun clearingRecentSearchesActsAtOnceAndOffersUndo() {
        var undone = 0
        show(SearchUi(open = true, cleared = true), SearchActions(onUndoClear = { undone++ }))
        rule.onNodeWithText("Recent searches cleared").assertIsDisplayed()
        rule.onNodeWithText("Undo").performClick()
        assertEquals(1, undone)
    }

    @Test fun recentSearchesHaveAClearButton() {
        var cleared = 0
        show(SearchUi(open = true, recent = listOf("one", "two")), SearchActions(onClearRecent = { cleared++ }))
        rule.onNodeWithText("Clear recent searches").performClick()
        assertEquals(1, cleared)
    }
}
