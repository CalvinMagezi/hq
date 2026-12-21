package online.agenthq.home

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class HomeFavouritesTest {
    @get:Rule val folder = TemporaryFolder()

    @Test fun toggleAddsAtTheEndThenRemoves() {
        val added = HomeFavourites().toggle("a").toggle("b")
        assertEquals(listOf("a", "b"), added.ids)
        assertTrue("a" in added)
        assertEquals(listOf("b"), added.toggle("a").ids)
    }

    @Test fun resolveKeepsOrderAndSkipsUninstalledApps() {
        val favourites = HomeFavourites(listOf("c", "gone", "a"))
        assertEquals(listOf(3, 1), favourites.resolve(mapOf("a" to 1, "b" to 2, "c" to 3)))
    }

    @Test fun decodeIgnoresBlankLinesAndDuplicates() {
        assertEquals(listOf("a", "b"), HomeFavourites.decode("a\n\n b \na\n").ids)
    }

    @Test fun roundTripsThroughTheStore() {
        val store = HomeFavouritesStore(folder.root)
        assertTrue(store.load().ids.isEmpty())
        val saved = HomeFavourites(listOf("one/Main", "two/Main"))
        assertTrue(store.save(saved))
        assertEquals("one/Main\ntwo/Main", File(folder.root, HomeFavouritesStore.FILE).readText())
        assertEquals(saved, HomeFavouritesStore(folder.root).load())
    }

    @Test fun unreadableDestinationReportsSaveFailure() {
        folder.newFolder(HomeFavouritesStore.FILE)
        val store = HomeFavouritesStore(folder.root)
        assertFalse(store.save(HomeFavourites(listOf("a"))))
        assertTrue(store.load().ids.isEmpty())
    }
}
