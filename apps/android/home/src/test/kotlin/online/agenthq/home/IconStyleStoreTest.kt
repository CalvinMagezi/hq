package online.agenthq.home

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class IconStyleStoreTest {
    @get:Rule val folder = TemporaryFolder()

    @Test fun roundTripsEachStyleAsPlainText() {
        val store = IconStyleStore(folder.root)
        for (style in IconStyle.entries) {
            assertTrue(store.save(style))
            assertEquals(style.name, File(folder.root, IconStyleStore.STYLE_FILE).readText())
            assertEquals(style, IconStyleStore(folder.root).load())
        }
    }

    @Test fun missingAndBadFilesDefaultToSystem() {
        val store = IconStyleStore(folder.root)
        assertEquals(IconStyle.System, store.load())
        File(folder.root, IconStyleStore.STYLE_FILE).writeText("unrecognized")
        assertEquals(IconStyle.System, store.load())
    }

    @Test fun unreadableDestinationReportsSaveFailure() {
        folder.newFolder(IconStyleStore.STYLE_FILE)
        val store = IconStyleStore(folder.root)
        assertFalse(store.save(IconStyle.Themed))
        assertEquals(IconStyle.System, store.load())
    }
}
