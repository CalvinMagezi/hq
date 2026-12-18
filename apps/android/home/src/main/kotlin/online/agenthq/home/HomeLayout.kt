package online.agenthq.home

import java.io.File
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import org.json.JSONArray
import org.json.JSONObject

internal const val HOME_COLUMNS = 4
internal const val HOME_ROWS = 5
internal const val DOCK_SLOTS = 5
internal const val HQ_PACKAGE = "online.agenthq.app"

internal data class HomeLayout(val grid: List<String>, val dock: List<String?>) {
    init {
        require(dock.size == DOCK_SLOTS)
    }

    fun reconcile(apps: List<String>): HomeLayout {
        val installed = apps.toSet()
        val kept = grid.filter(installed::contains).distinct()
        return HomeLayout(kept + (apps - kept.toSet()), dock.map { it?.takeIf(installed::contains) })
    }

    fun encode(): String = JSONObject()
        .put("grid", JSONArray(grid))
        .put("dock", JSONArray(dock.map { it ?: JSONObject.NULL }))
        .toString()

    companion object {
        fun firstRun(sortedApps: List<String>, dockCandidates: List<List<String>>): HomeLayout {
            val installed = sortedApps.toSet()
            val placed = mutableSetOf<String>()
            val dock = List(DOCK_SLOTS) { slot ->
                dockCandidates.getOrNull(slot)?.firstOrNull { it in installed && placed.add(it) }
            }
            return HomeLayout(sortedApps.distinct(), dock)
        }

        fun decode(json: String): HomeLayout? = runCatching {
            val encoded = JSONObject(json)
            val grid = encoded.getJSONArray("grid")
            val dock = encoded.getJSONArray("dock")
            require(dock.length() == DOCK_SLOTS)
            HomeLayout(
                List(grid.length()) { grid.getString(it) },
                List(DOCK_SLOTS) { if (dock.isNull(it)) null else dock.getString(it) },
            )
        }.getOrNull()
    }
}

internal class LayoutStore(private val file: File) {
    fun read(): HomeLayout? = runCatching { HomeLayout.decode(file.readText()) }.getOrNull()

    fun write(layout: HomeLayout): Boolean =
        runCatching { writeAtomically(file, layout.encode()) }.isSuccess
}

internal fun writeAtomically(file: File, content: String) {
    val temporary = File.createTempFile(file.name, ".tmp", file.parentFile)
    try {
        temporary.writeText(content)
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
