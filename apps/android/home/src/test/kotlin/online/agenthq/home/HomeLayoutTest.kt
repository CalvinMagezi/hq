package online.agenthq.home

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class HomeLayoutTest {
    @get:Rule val folder = TemporaryFolder()

    @Test fun layoutSurvivesReloadAndPreservesEmptySlotsAndPages() {
        val file = folder.newFile()
        val layout = layout("camera", "phone").copy(reduceMotion = true).addPage()
            .move("phone", grid(1), HomeCell.Dock(2)).remove("camera", grid(0))
        assertTrue(LayoutStore(file).write(layout))
        assertEquals(layout, LayoutStore(file).read())

        file.writeText("invalid")
        assertNull(LayoutStore(file).read())
    }

    @Test fun loadsUnversionedAndExplicitV1FilesWithDockTakingPrecedence() {
        val file = folder.newFile()
        val store = LayoutStore(file)
        val legacy = """"grid":["camera","notes","phone"],"dock":["phone",null,"camera",null,null]"""
        for (prefix in listOf("", """"v":1,""")) {
            file.writeText("{$prefix$legacy}")
            val migrated = requireNotNull(store.read())
            assertEquals(listOf(null, "notes", null), migrated.grid.take(3))
            assertEquals(listOf("phone", null, "camera", null, null), migrated.dock)
            assertTrue(store.write(migrated))
            assertEquals(migrated, store.read())
            assertTrue(file.readText().contains(""""v":3"""))
        }
    }

    @Test fun firstRunUsesEachAppOnceAndRespectsDockPriority() {
        val apps = listOf("browser", "camera", "hq", "notes", "phone")
        val candidates = listOf(listOf("missing", "phone"), listOf("phone"), listOf("camera"), listOf("browser"), listOf("hq"))
        val layout = HomeLayout.firstRun(apps, candidates)
        assertEquals(listOf("notes"), layout.grid.filterNotNull())
        assertEquals(listOf("phone", null, "camera", "browser", "hq"), layout.dock)
    }

    @Test fun refreshLeavesEmptySlotsAndAppendsNewAppsWithoutRestoringRemovedApps() {
        val layout = layout("beta", "gamma", "notes").remove("beta", grid(0))
        val refreshed = layout.reconcile(listOf("alpha", "beta", "notes"))
        assertEquals(listOf(null, null, "notes", "alpha"), refreshed.grid.take(4))
    }

    @Test fun movesAcrossPagesAndLeavesTheSourceCellEmpty() {
        val layout = layout("camera").addPage().move("camera", grid(0), grid(4, page = 1))
        assertNull(layout[grid(0)])
        assertEquals("camera", layout[grid(4, page = 1)])
    }

    @Test fun swapsWithinPageAndIntoAFullDock() {
        val dockApps = List(DOCK_SLOTS) { "dock-$it" }
        val layout = HomeLayout.firstRun(listOf("camera", "phone") + dockApps, dockApps.map(::listOf))
        val swapped = layout.move("camera", grid(0), grid(1))
        assertEquals("phone", swapped[grid(0)])
        val dock = HomeCell.Dock(2)
        val moved = swapped.move("camera", grid(1), dock)
        assertEquals("camera", moved[dock])
        assertEquals(dockApps[2], moved[grid(1)])
        assertEquals(DOCK_SLOTS, moved.dock.filterNotNull().size)
    }

    @Test fun ignoresSameCellAndStaleOrInvalidSource() {
        val layout = layout("camera")
        assertEquals(layout, layout.move("camera", grid(0), grid(0)))
        assertEquals(layout, layout.move("phone", grid(0), grid(1)))
        assertEquals(layout, layout.move("camera", grid(0), grid(0, page = 1)))
    }

    @Test fun prunesOnlyEmptyTrailingPagesAndKeepsAtLeastOne() {
        val layout = layout("camera").addPage().addPage().addPage()
            .move("camera", grid(0), grid(0, page = 2))
        val pruned = layout.prunePages()
        assertEquals(3, pruned.pageCount)
        assertEquals("camera", pruned[grid(0, page = 2)])
        assertEquals(1, pruned.remove("camera", grid(0, page = 2)).prunePages().pageCount)
    }

    @Test fun drawerAddsOnlyOnceAndRelocatesOccupantEvenWhenPageIsFull() {
        val layout = layout(*Array(PAGE_CAPACITY) { "app-$it" })
        assertEquals(layout, layout.addFromDrawer("app-0", grid(1)))
        val added = layout.addFromDrawer("camera", grid(1))
        assertEquals("camera", added[grid(1)])
        assertEquals("app-1", added[grid(0, page = 1)])
        assertEquals(added, added.addFromDrawer("camera", grid(2)))
    }

    @Test fun drawerRejectsAnAppAlreadyInTheDockAndCanFillAnEmptyCell() {
        val layout = layout("camera").move("camera", grid(0), HomeCell.Dock(0))
        assertEquals(layout, layout.addFromDrawer("camera", grid(0)))
        assertEquals("phone", layout.addFromDrawer("phone", grid(0))[grid(0)])
    }

    @Test fun drawerCanRestoreAnAppRemovedFromHome() {
        val removed = layout("camera").remove("camera", grid(0))
        val restored = removed.addFromDrawer("camera", grid(1))
        assertEquals("camera", restored[grid(1)])
        assertEquals(emptySet<String>(), restored.drawerOnly)
        assertEquals(restored, restored.reconcile(listOf("camera")))
    }

    private fun layout(vararg apps: String): HomeLayout = HomeLayout.firstRun(apps.toList(), emptyList())

    private fun grid(slot: Int, page: Int = 0) = HomeCell.Grid(page, slot)
}
