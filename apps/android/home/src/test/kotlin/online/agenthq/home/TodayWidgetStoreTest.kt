package online.agenthq.home

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class TodayWidgetStoreTest {
    @get:Rule val folder = TemporaryFolder()

    @Test fun missingAndBadFilesShowEveryWidget() {
        val store = TodayWidgetStore(folder.root)
        assertTrue(TodayWidget.entries.all { store.load().shows(it) })
        File(folder.root, TodayWidgetStore.FILE).writeText("Approvals=maybe\nUnknown=off\nCalendar=off\n")
        val loaded = store.load()
        assertTrue(loaded.shows(TodayWidget.Approvals))
        assertTrue(loaded.shows(TodayWidget.Helpers))
        assertTrue(loaded.shows(TodayWidget.RecentVault))
        assertFalse(loaded.shows(TodayWidget.Calendar))
    }

    @Test fun togglesPersistAsPlainFileAndReload() {
        val store = TodayWidgetStore(folder.root)
        var visibility = TodayWidgetVisibility()
        visibility = visibility.toggle(TodayWidget.Calendar)
        visibility = visibility.toggle(TodayWidget.Approvals)
        assertTrue(store.save(visibility))
        val text = File(folder.root, TodayWidgetStore.FILE).readText()
        assertTrue(text.contains("Approvals=off"))
        assertTrue(text.contains("Calendar=off"))
        assertTrue(text.contains("Helpers=on"))
        val reloaded = TodayWidgetStore(folder.root).load()
        assertEquals(visibility, reloaded)
    }

    @Test fun failedWriteIsReported() {
        folder.newFolder(TodayWidgetStore.FILE)
        val store = TodayWidgetStore(folder.root)
        assertFalse(store.save(TodayWidgetVisibility().toggle(TodayWidget.Helpers)))
    }
}
