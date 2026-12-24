package online.agenthq.home

import java.io.File
import java.io.FileOutputStream
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import org.json.JSONArray
import org.json.JSONObject

internal const val HOME_COLUMNS = 4
internal const val HOME_ROWS = 5
internal const val DOCK_SLOTS = 5
internal const val HQ_PACKAGE = "online.agenthq.app"

internal const val PAGE_CAPACITY = HOME_COLUMNS * HOME_ROWS
private const val LEGACY_LAYOUT_VERSION = 1
private const val ICON_LAYOUT_VERSION = 2
private const val LAYOUT_VERSION = 3

internal sealed interface HomeCell {
    data class Grid(val page: Int, val slot: Int) : HomeCell
    data class Dock(val slot: Int) : HomeCell
}

internal data class HomeLayout(
    val grid: List<String?>,
    val dock: List<String?>,
    val reduceMotion: Boolean = false,
    val drawerOnly: Set<String> = emptySet(),
    val widgets: List<HomeWidgetPlacement> = emptyList(),
) {
    private val covered = buildMap {
        for (widget in widgets) {
            for (cell in widget.coveredCells()) require(put(cell, widget) == null)
        }
    }

    init {
        require(grid.isNotEmpty() && grid.size % PAGE_CAPACITY == 0)
        require(dock.size == DOCK_SLOTS)
        require(widgets.distinctBy { it.appWidgetId }.size == widgets.size)
        require(covered.keys.all { contains(it) && this[it] == null })
        val occupied = (grid + dock).filterNotNull()
        require(occupied.size == occupied.toSet().size && occupied.none(drawerOnly::contains))
    }

    val pageCount: Int get() = grid.size / PAGE_CAPACITY

    operator fun get(cell: HomeCell): String? {
        if (!contains(cell)) return null
        return when (cell) {
            is HomeCell.Grid -> grid[cell.page * PAGE_CAPACITY + cell.slot]
            is HomeCell.Dock -> dock[cell.slot]
        }
    }

    private fun contains(cell: HomeCell): Boolean = when (cell) {
        is HomeCell.Grid -> cell.page in 0 until pageCount && cell.slot in 0 until PAGE_CAPACITY
        is HomeCell.Dock -> cell.slot in dock.indices
    }

    fun widgetAt(cell: HomeCell?): HomeWidgetPlacement? = covered[cell]

    fun isOccupied(cell: HomeCell, exceptWidget: Int? = null): Boolean =
        this[cell] != null || (widgetAt(cell)?.let { it.appWidgetId != exceptWidget } == true)

    private fun gridCell(index: Int) = HomeCell.Grid(index / PAGE_CAPACITY, index % PAGE_CAPACITY)

    fun move(app: String, from: HomeCell, to: HomeCell): HomeLayout {
        if (from == to || !contains(to) || widgetAt(to) != null || this[from] != app) return this
        val destination = this[to]
        return editCells(mapOf(from to destination, to to app))
    }

    fun remove(app: String, cell: HomeCell): HomeLayout =
        if (this[cell] == app) editCells(mapOf(cell to null)).copy(drawerOnly = drawerOnly + app) else this

    fun addFromDrawer(app: String, to: HomeCell.Grid): HomeLayout {
        if (!contains(to) || widgetAt(to) != null || app in grid || app in dock) return this
        val restored = copy(drawerOnly = drawerOnly - app)
        val displaced = this[to] ?: return restored.editCells(mapOf(to to app))
        val vacant = grid.indices.firstOrNull { !isOccupied(gridCell(it)) }
        val space = if (vacant == null) restored.addPage() else restored
        val spare = gridCell(vacant ?: grid.size)
        return space.editCells(mapOf(to to app, spare to displaced))
    }

    private fun editCells(cells: Map<HomeCell, String?>): HomeLayout {
        val nextGrid = grid.toMutableList()
        val nextDock = dock.toMutableList()
        for ((cell, app) in cells) {
            when (cell) {
                is HomeCell.Grid -> nextGrid[cell.page * PAGE_CAPACITY + cell.slot] = app
                is HomeCell.Dock -> nextDock[cell.slot] = app
            }
        }
        return copy(grid = nextGrid, dock = nextDock)
    }

    fun addPage(): HomeLayout = copy(grid = grid + List<String?>(PAGE_CAPACITY) { null })

    fun prunePages(): HomeLayout {
        val lastOccupied = grid.indices.lastOrNull { isOccupied(gridCell(it)) } ?: -1
        val pages = if (lastOccupied < 0) 1 else lastOccupied / PAGE_CAPACITY + 1
        return copy(grid = grid.take(pages * PAGE_CAPACITY))
    }

    fun reconcile(apps: List<String>, validWidget: (HomeWidgetPlacement) -> Boolean = { true }): HomeLayout {
        val keptWidgets = widgets.filter(validWidget)
        val widgetCells = keptWidgets.flatMap(HomeWidgetPlacement::coveredCells).toSet()
        val installed = apps.toSet()
        val keptGrid = grid.map { it?.takeIf(installed::contains) }
        val keptDock = dock.map { it?.takeIf(installed::contains) }
        val hidden = drawerOnly.intersect(installed)
        val placed = (keptGrid + keptDock).filterNotNull().toSet()
        val newApps = installed - placed - hidden
        val nextSlot = keptGrid.indexOfLast { it != null } + 1
        val updated = keptGrid.toMutableList()
        var index = nextSlot
        for (app in newApps) {
            while (gridCell(index) in widgetCells) index++
            if (index == updated.size) updated.add(app) else updated[index] = app
            index++
        }
        return copy(
            grid = padGrid(updated),
            dock = keptDock,
            drawerOnly = hidden,
            widgets = keptWidgets,
        )
    }

    fun encode(): String = JSONObject()
        .put("v", LAYOUT_VERSION)
        .put("reduceMotion", reduceMotion)
        .put("drawerOnly", encodeSlots(drawerOnly.sorted()))
        .put("grid", encodeSlots(grid))
        .put("dock", encodeSlots(dock))
        .put("widgets", encodeWidgets(widgets))
        .toString()

    companion object {
        fun firstRun(sortedApps: List<String>, dockCandidates: List<List<String>>): HomeLayout {
            val installed = sortedApps.toSet()
            val placed = mutableSetOf<String>()
            val dock = List(DOCK_SLOTS) { slot ->
                dockCandidates.getOrNull(slot)?.firstOrNull { it in installed && placed.add(it) }
            }
            return HomeLayout(padGrid(sortedApps.filter(placed::add)), dock)
        }

        fun decode(json: String): HomeLayout? = runCatching {
            val encoded = JSONObject(json)
            val grid = decodeSlots(encoded.getJSONArray("grid"))
            val dock = decodeSlots(encoded.getJSONArray("dock"))
            val version = encoded.optInt("v", LEGACY_LAYOUT_VERSION)
            when (version) {
                LEGACY_LAYOUT_VERSION -> migrate(grid, dock)
                ICON_LAYOUT_VERSION, LAYOUT_VERSION -> HomeLayout(
                    grid, dock, encoded.optBoolean("reduceMotion"),
                    encoded.optJSONArray("drawerOnly")?.let(::decodeSlots).orEmpty().filterNotNull().toSet(),
                    if (version == LAYOUT_VERSION) decodeWidgets(encoded.getJSONArray("widgets")) else emptyList(),
                )
                else -> null
            }
        }.getOrNull()

        private fun migrate(grid: List<String?>, dock: List<String?>): HomeLayout {
            val placed = mutableSetOf<String>()
            val uniqueDock = dock.map { it?.takeIf(placed::add) }
            return HomeLayout(padGrid(grid.map { it?.takeIf(placed::add) }), uniqueDock).prunePages()
        }

        private fun padGrid(grid: List<String?>): List<String?> {
            val pages = ((grid.size + PAGE_CAPACITY - 1) / PAGE_CAPACITY).coerceAtLeast(1)
            return grid + List<String?>(pages * PAGE_CAPACITY - grid.size) { null }
        }

        private fun encodeSlots(slots: List<String?>): JSONArray =
            JSONArray(slots.map { it ?: JSONObject.NULL })

        private fun decodeSlots(slots: JSONArray): List<String?> =
            List(slots.length()) { if (slots.isNull(it)) null else slots.getString(it) }
    }
}

internal class LayoutStore(private val file: File) {
    fun read(): HomeLayout? = runCatching { HomeLayout.decode(file.readText()) }.getOrNull()

    fun write(layout: HomeLayout): Boolean =
        runCatching { writeAtomically(file, layout.encode()) }.isSuccess
}

/** Replaces [file] in one step. [durable] waits until it is on the disk, so a phone that dies right after still has it. */
internal fun writeAtomically(file: File, content: String, durable: Boolean = true) {
    val temporary = File.createTempFile(file.name, ".tmp", file.parentFile)
    try {
        FileOutputStream(temporary).use { out ->
            out.write(content.toByteArray())
            if (durable) out.fd.sync()
        }
        Files.move(
            temporary.toPath(),
            file.toPath(),
            StandardCopyOption.ATOMIC_MOVE,
            StandardCopyOption.REPLACE_EXISTING,
        )
    } finally {
        temporary.delete()
    }
}
