package online.agenthq.home

import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.offset
import androidx.compose.runtime.Composable
import androidx.compose.runtime.key
import androidx.compose.ui.Modifier

@Composable
internal fun HomeGrid(
    page: Int,
    snapshot: LauncherSnapshot?,
    modifier: Modifier,
    arrangement: HomeArrangement,
    tilt: () -> Float,
    launch: (LaunchableApp) -> Unit,
    host: HomeWidgetHost,
) {
    val background = HomeTarget(emptyPage = page)
    BoxWithConstraints(modifier.fillMaxWidth().homeTarget(arrangement, background)) {
        val cellWidth = maxWidth / HOME_COLUMNS
        val cellHeight = maxHeight / HOME_ROWS
        Column(Modifier.fillMaxSize()) {
            repeat(HOME_ROWS) { row ->
                val cells = List(HOME_COLUMNS) { column -> HomeCell.Grid(page, row * HOME_COLUMNS + column) }
                HomeRow(snapshot, cells, arrangement, tilt, launch, Modifier.weight(1f))
            }
        }
        snapshot?.layout?.widgets?.filter { it.page == page }?.forEach { widget ->
            key(widget.appWidgetId) {
                HomeWidgetTile(
                    widget, host, arrangement,
                    Modifier.offset(cellWidth * widget.column, cellHeight * widget.row),
                    cellWidth * widget.span.columns, cellHeight * widget.span.rows,
                )
            }
        }
    }
}
