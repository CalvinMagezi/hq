package online.agenthq.home

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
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

    @Test fun moveLandsOnTheTargetInBothDirections() {
        val favourites = HomeFavourites(listOf("a", "b", "c"))
        assertEquals(listOf("b", "c", "a"), favourites.move("a", "c").ids)
        assertEquals(listOf("c", "a", "b"), favourites.move("c", "a").ids)
        assertEquals(favourites, favourites.move("a", "a"))
        assertEquals(favourites, favourites.move("a", "missing"))
        assertEquals(favourites, favourites.move("missing", "a"))
    }

    @Test fun moveSkipsOverAnUninstalledAppWithoutLosingIt() {
        val favourites = HomeFavourites(listOf("a", "gone", "b"))
        assertEquals(listOf("gone", "b", "a"), favourites.move("a", "b").ids)
    }

    @Test fun dragFindsItsSlot() {
        assertEquals(0, dockTarget(0, 20f, 56f, 3))
        assertEquals(1, dockTarget(0, 40f, 56f, 3))
        assertEquals(2, dockTarget(0, 500f, 56f, 3))
        assertEquals(0, dockTarget(2, -500f, 56f, 3))
    }

    @Test fun restingIconsStepAsideOnlyBetweenTheTwoSlots() {
        assertEquals(listOf(0, -1, -1, 0), (0..3).map { dockShift(it, 0, 2) })
        assertEquals(listOf(1, 1, 0, 0), (0..3).map { dockShift(it, 2, 0) })
    }

    @Test fun pressInAGapHoldsNothing() {
        assertEquals(1, dockSlotAt(60f, 56f, 48f, 3))
        assertNull(dockSlotAt(50f, 56f, 48f, 3))
        assertNull(dockSlotAt(200f, 56f, 48f, 3))
        assertNull(dockSlotAt(-1f, 56f, 48f, 3))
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
