package online.agenthq.home

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class HomeWidgetPlacementTest {
    private val span = WidgetSpan(2, 2)
    private val provider = "example.widgets/example.widgets.Clock"

    @Test fun providerSizeRoundsUpAndClampsToGrid() {
        assertEquals(span, WidgetSpan.fromSize(71, 101, 70f, 100f))
        assertEquals(WidgetSpan(4, 5), WidgetSpan.fromSize(500, 600, 70f, 100f))
        assertEquals(WidgetSpan(1, 1), WidgetSpan.fromSize(0, 0, 70f, 100f))
    }

    @Test fun findsFreeRectangleInRowOrderAndAddsPageWhenNeeded() {
        val empty = layout()
        assertEquals(cell(1), layout("app").firstFreeRectangle(0, span))
        assertNull(empty.firstFreeRectangle(1, span))
        val full = empty.addWidget(1, provider, 0, WidgetSpan(4, 5))
        assertNull(full.firstFreeRectangle(0, span))
        assertEquals(cell(0, 1), full.addWidget(2, provider, 0, span).widgets.last().coveredCells().first())
    }

    @Test fun rejectsOverlapsAndOutOfBoundsButAllowsMovingOverOwnCells() {
        val initial = layout("app").addWidget(1, provider, 0, span).addWidget(2, provider, 0, span).moveWidget(2, cell(12))
        assertEquals(initial, initial.moveWidget(1, cell(0)))
        assertEquals(initial, initial.moveWidget(1, cell(8)))
        assertEquals(initial, initial.moveWidget(1, cell(3)))
        assertEquals(initial, initial.moveWidget(1, cell(17)))
        val moved = initial.moveWidget(1, cell(5))
        assertEquals(listOf(cell(5), cell(6), cell(9), cell(10)), moved.widgets.first().coveredCells())
        assertEquals(1, moved.removeWidget(2).widgets.size)
        assertFalse(moved.removeWidget(1).isOccupied(cell(6)))
    }

    @Test fun coveredCellsBlockIconDropsRelocationAndNewApps() {
        val initial = layout("app").addWidget(1, provider, 0, span)
        assertTrue(initial.isOccupied(cell(6)))
        assertNull(initial[cell(6)])
        assertEquals(initial, initial.move("app", cell(0), cell(6)))
        assertEquals(initial, initial.addFromDrawer("new", cell(6)))
        assertEquals("app", initial.addFromDrawer("new", cell(0))[cell(3)])
        assertEquals("new", initial.reconcile(listOf("app", "new"))[cell(3)])
        val reconciled = initial.reconcile(listOf("app", "new")) { false }
        assertTrue(reconciled.widgets.isEmpty())
        assertEquals("new", reconciled[cell(1)])
    }

    @Test fun keepsWidgetOnlyPagesAndRoundTripsV3() {
        val placed = layout().addPage().addWidget(1, provider, 1, span)
        assertEquals(placed, placed.prunePages())
        assertEquals(placed, HomeLayout.decode(placed.encode()))
        assertEquals(1, placed.removeWidget(1).prunePages().pageCount)
    }

    @Test fun v2PreservesLayoutSettingsAndMigratesToV3() {
        val initial = layout("app").remove("app", cell(0)).copy(reduceMotion = true).addPage()
        val v2 = JSONObject(initial.encode()).put("v", 2).apply { remove("widgets") }
        val migrated = requireNotNull(HomeLayout.decode(v2.toString()))
        assertEquals(initial, migrated)
        assertEquals(3, JSONObject(migrated.encode()).getInt("v"))
    }

    private fun layout(vararg apps: String) = HomeLayout.firstRun(apps.toList(), emptyList())

    private fun cell(slot: Int, page: Int = 0) = HomeCell.Grid(page, slot)
}
