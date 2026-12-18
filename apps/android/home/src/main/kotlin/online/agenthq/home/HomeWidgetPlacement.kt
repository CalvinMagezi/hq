package online.agenthq.home

import kotlin.math.ceil
import org.json.JSONArray
import org.json.JSONObject

internal data class WidgetSpan(val columns: Int, val rows: Int) {
    init {
        require(columns in 1..HOME_COLUMNS && rows in 1..HOME_ROWS)
    }

    companion object {
        fun fromSize(minWidth: Int, minHeight: Int, cellWidth: Float, cellHeight: Float) =
            WidgetSpan(cellsNeeded(minWidth, cellWidth, HOME_COLUMNS), cellsNeeded(minHeight, cellHeight, HOME_ROWS))

        private fun cellsNeeded(minimum: Int, cell: Float, limit: Int): Int =
            if (minimum <= 0) 1 else ceil(minimum / cell).toInt().coerceIn(1, limit)
    }
}

internal data class HomeWidgetPlacement(
    val appWidgetId: Int,
    val provider: String,
    val page: Int,
    val column: Int,
    val row: Int,
    val span: WidgetSpan,
) {
    init {
        require(appWidgetId > 0 && '/' in provider && page >= 0)
        require(column in 0..(HOME_COLUMNS - span.columns) && row in 0..(HOME_ROWS - span.rows))
    }

    fun coveredCells(): List<HomeCell.Grid> = rectangleCells(page, column, row, span)
}

private fun rectangleCells(page: Int, column: Int, row: Int, span: WidgetSpan): List<HomeCell.Grid> =
    (row until row + span.rows).flatMap { y ->
        (column until column + span.columns).map { x -> HomeCell.Grid(page, y * HOME_COLUMNS + x) }
    }

internal fun HomeLayout.firstFreeRectangle(page: Int, span: WidgetSpan): HomeCell.Grid? {
    if (page !in 0 until pageCount) return null
    for (row in 0..(HOME_ROWS - span.rows)) {
        for (column in 0..(HOME_COLUMNS - span.columns)) {
            if (rectangleCells(page, column, row, span).none { isOccupied(it) }) {
                return HomeCell.Grid(page, row * HOME_COLUMNS + column)
            }
        }
    }
    return null
}

internal fun HomeLayout.addWidget(id: Int, provider: String, page: Int, span: WidgetSpan): HomeLayout {
    if (widgets.any { it.appWidgetId == id }) return this
    val vacant = firstFreeRectangle(page, span)
    val layout = if (vacant == null) addPage() else this
    val cell = vacant ?: HomeCell.Grid(pageCount, 0)
    val widget = HomeWidgetPlacement(id, provider, cell.page, cell.slot % HOME_COLUMNS, cell.slot / HOME_COLUMNS, span)
    return layout.copy(widgets = widgets + widget)
}

internal fun HomeLayout.moveWidget(id: Int, to: HomeCell.Grid): HomeLayout {
    val widget = widgets.firstOrNull { it.appWidgetId == id } ?: return this
    val column = to.slot % HOME_COLUMNS
    val row = to.slot / HOME_COLUMNS
    if (to.page !in 0 until pageCount || to.slot < 0) return this
    if (column + widget.span.columns > HOME_COLUMNS || row + widget.span.rows > HOME_ROWS) return this
    val moved = widget.copy(page = to.page, column = column, row = row)
    if (moved.coveredCells().any { isOccupied(it, exceptWidget = id) }) return this
    return copy(widgets = widgets.map { if (it == widget) moved else it })
}

internal fun HomeLayout.removeWidget(id: Int): HomeLayout =
    copy(widgets = widgets.filterNot { it.appWidgetId == id })

internal fun encodeWidgets(widgets: List<HomeWidgetPlacement>): JSONArray = JSONArray(widgets.map { widget ->
    JSONObject().put("appWidgetId", widget.appWidgetId).put("provider", widget.provider)
        .put("page", widget.page).put("column", widget.column).put("row", widget.row)
        .put("spanColumns", widget.span.columns).put("spanRows", widget.span.rows)
})

internal fun decodeWidgets(encoded: JSONArray): List<HomeWidgetPlacement> = List(encoded.length()) { index ->
    val widget = encoded.getJSONObject(index)
    HomeWidgetPlacement(
        widget.getInt("appWidgetId"), widget.getString("provider"), widget.getInt("page"),
        widget.getInt("column"), widget.getInt("row"),
        WidgetSpan(widget.getInt("spanColumns"), widget.getInt("spanRows")),
    )
}
