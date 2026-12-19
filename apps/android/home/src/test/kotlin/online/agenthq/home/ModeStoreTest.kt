package online.agenthq.home

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class ModeStoreTest {
    @get:Rule val folder = TemporaryFolder()

    @Test fun persistsPlainStringAndPublishesCurrentMode() {
        val store = ModeStore(folder.root)
        for (mode in Mode.entries) {
            assertTrue(store.save(mode))
            assertEquals(mode.name, File(folder.root, ModeStore.MODE_FILE).readText())
            assertEquals(mode, store.mode.value)
            assertEquals(mode, ModeStore(folder.root).load())
        }
    }

    @Test fun missingAndBadFilesDefaultToNormal() {
        assertEquals(Mode.Normal, ModeStore(folder.root).mode.value)
        File(folder.root, ModeStore.MODE_FILE).writeText("unrecognized")
        assertEquals(Mode.Normal, ModeStore(folder.root).mode.value)
    }

    @Test fun failedWriteKeepsPreviousMode() {
        folder.newFolder(ModeStore.MODE_FILE)
        val store = ModeStore(folder.root)
        assertFalse(store.save(Mode.Focus))
        assertEquals(Mode.Normal, store.mode.value)
    }

    @Test fun modesDetermineGridPageAndPanelVisibility() {
        val normal = Mode.Normal.visibility()
        val focus = Mode.Focus.visibility()
        val meeting = Mode.Meeting.visibility()
        assertTrue(normal.showIconGrid)
        assertEquals(5, normal.pagerPages(layoutPages = 3, editing = true, style = HomeStyle.Classic))
        assertFalse(normal.needsYouFirst)
        assertFalse(focus.showIconGrid)
        assertEquals(4, focus.pagerPages(layoutPages = 3, editing = true, style = HomeStyle.Classic))
        assertFalse(focus.needsYouFirst)
        assertTrue(meeting.showIconGrid)
        assertEquals(2, meeting.pagerPages(layoutPages = 3, editing = true, style = HomeStyle.Classic))
        assertTrue(meeting.needsYouFirst)
    }

    @Test fun layoutPagesStartAfterToday() {
        assertEquals(0, FIRST_HOME_PAGE.toHomePage())
        assertEquals(FIRST_HOME_PAGE, 0.toPagerPage())
        assertEquals(4, 4.toPagerPage().toHomePage())
    }

    @Test fun minimalStartsOnTodayAndEndsWithAllAppsInEveryMode() {
        assertEquals(TODAY_PAGE, HomeStyle.Minimal.startPage)
        assertEquals(FIRST_HOME_PAGE, HomeStyle.Classic.startPage)
        for (mode in Mode.entries) {
            val visibility = mode.visibility()
            assertEquals(0, visibility.visibleHomePages(3, HomeStyle.Minimal))
            for (editing in listOf(false, true)) {
                assertEquals(ALL_APPS_PAGE, visibility.pagerPages(3, editing, HomeStyle.Minimal) - 1)
            }
        }
    }
}
