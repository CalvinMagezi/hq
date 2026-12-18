package online.agenthq.home

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class HomeLayoutTest {
    @get:Rule val folder = TemporaryFolder()

    @Test fun layoutSurvivesReloadAndPreservesEmptyDockSlots() {
        val file = folder.newFile()
        val layout = HomeLayout(listOf("apps/.Camera", "apps/.Phone"), listOf("apps/.Phone", null, "apps/.Camera", null, null))
        assertTrue(LayoutStore(file).write(layout))
        assertEquals(layout, LayoutStore(file).read())

        file.writeText("invalid")
        assertNull(LayoutStore(file).read())
    }

    @Test fun firstRunKeepsAlphabeticalGridAndPicksInstalledDockCandidatesInPriorityOrder() {
        val apps = listOf("browser", "camera", "hq", "notes", "phone")
        val candidates = listOf(
            listOf("missing", "phone"),
            listOf("phone"),
            listOf("camera"),
            listOf("browser"),
            listOf("hq"),
        )
        val layout = HomeLayout.firstRun(apps, candidates)
        assertEquals(apps, layout.grid)
        assertEquals(listOf("phone", null, "camera", "browser", "hq"), layout.dock)
    }

    @Test fun refreshKeepsExistingOrderClearsRemovedSlotsAndAppendsNewApps() {
        val layout = HomeLayout(listOf("beta", "gamma"), listOf("gamma", null, null, null, null))
        val refreshed = layout.reconcile(listOf("alpha", "beta"))
        assertEquals(listOf("beta", "alpha"), refreshed.grid)
        assertEquals(List<String?>(DOCK_SLOTS) { null }, refreshed.dock)
    }
}
