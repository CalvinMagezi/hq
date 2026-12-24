package example.hq.spike.ui.chat.blocks

import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.Text
import kotlinx.coroutines.launch
import androidx.compose.runtime.setValue
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.remember
import androidx.compose.runtime.mutableStateOf
import androidx.compose.material3.TextButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.AlertDialog
import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.HqServices
import example.hq.spike.data.SheetCell
import example.hq.spike.data.SheetView
import example.hq.spike.data.TileView
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import example.hq.spike.data.suiteAddColumn
import example.hq.spike.data.suiteAddRow
import example.hq.spike.data.suiteEditCell
import example.hq.spike.data.suitePlot
import example.hq.spike.data.suiteSheet
import example.hq.spike.data.suiteTile
import example.hq.spike.ui.theme.HqKeyboard
import example.hq.spike.ui.shell.rememberLeaveTyped
import example.hq.spike.ui.notes.editProblem
import example.hq.spike.ui.notes.keepShown
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableIntStateOf

/** Counts the sheet edits made in the note being read, so its tiles and plots ask hq again. Null where nothing can be edited. */
val LocalBlocksRevision = compositionLocalOf<androidx.compose.runtime.MutableIntState?> { null }

/** The vault path of the note being read, so a `sheet` block can ask hq for its cells. Null in chat, where a sheet stays a code block. */
val LocalNotePath = compositionLocalOf<String?> { null }

/** What a fixed screen (`--es fixture n-suite-sheet`) draws instead of asking hq. */
object SheetFixture {
    var view: SheetView? = null
    var tile: TileView? = null
    var plot: String? = null
}

private val CellMinWidth = 72.dp
private val CellMaxWidth = 168.dp

/**
 * A `sheet` block as a grid. hq calculates and formats every cell (formulas, UGX); this only draws what it is told: the first
 * row as a header, numbers to the right, a formula or an error marked the way the cell says. At most 30 rows by 10 columns
 * arrive, so a large sheet shows its start and says how much more there is.
 */
@Composable
fun SheetBlockView(block: Block.Sheet, onCopied: () -> Unit) {
    val path = LocalNotePath.current
    val fixed = SheetFixture.view
    if (path == null && fixed == null) {
        CodeBlockView("sheet", block.source, onCopied)
        return
    }
    if (!block.closed) {
        BlockFrame { Text(stringResource(R.string.suite_sheet_drawing), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(12.dp)) }
        return
    }
    val context = LocalContext.current
    val client = HqServices.get(context).client
    val revision = LocalBlocksRevision.current
    // The revision moves when the note was written by someone else (a `note_changed` event), so the cells are asked for again.
    val outside = revision?.intValue
    var loaded by remember(path, block.index) { mutableStateOf(fixed?.let { Result.success(it) }) }
    var editing by remember { mutableStateOf<EditTarget?>(null) }
    val scope = rememberCoroutineScope()
    var again by remember { mutableIntStateOf(0) }
    LaunchedEffect(path, block.index, outside, again) {
        if (fixed == null && path != null) loaded = keepShown(loaded, runCatching { client.suiteSheet(path, block.index) })
    }
    val offline = stringResource(R.string.notes_edit_offline)
    val refused = stringResource(R.string.suite_sheet_edit_failed)
    fun saved(fresh: SheetView?) {
        fresh?.let { loaded = Result.success(it) }
        editing = null
        if (revision != null) revision.intValue++ else again++
    }
    when (val r = loaded) {
        null -> BlockFrame { Text(stringResource(R.string.suite_sheet_drawing), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(12.dp)) }
        else -> r.fold({
            val canEdit = path != null && fixed == null
            SheetGrid(it, canEdit) { row, col, cell -> editing = EditTarget(row, col, cell.raw) }
            // The note reader's text selection reaches into a dialog (a different window), and its sorting then fails; selection is off for it.
            editing?.let { target ->
                DisableSelection {
                CellEditDialog(
                    target,
                    onDismiss = { editing = null },
                    onStructure = { column, failed ->
                        scope.launch {
                            runCatching {
                                // Table row 1 is the first row under the header, so "below this row" is before row + 1.
                                if (column) client.suiteAddColumn(path!!, block.index, context.getString(R.string.suite_sheet_new_column, it.rows.firstOrNull()?.size?.plus(1) ?: 1))
                                else client.suiteAddRow(path!!, block.index, (target.row + 1).takeIf { row -> row <= it.rowCount })
                            }
                                // It is in the note now. A failed read after this is no reason to say otherwise, or the next tap adds a second one.
                                .onSuccess { saved(null) }
                                .onFailure { e -> failed(editProblem(e, offline, refused)) }
                        }
                    },
                    onSave = { text, failed ->
                        scope.launch {
                            runCatching { client.suiteEditCell(path!!, block.index, target.row, target.col, target.raw, text) }
                                .onSuccess { fresh -> saved(fresh) }
                                .onFailure { e -> failed(editProblem(e, offline, refused)) }
                        }
                    },
                )
                }
            }
        }, { CodeBlockView("sheet", block.source, onCopied) })
    }
}

/** The cell being edited: its place in the sheet (zero-based) and what it held when it was opened. */
private data class EditTarget(val row: Int, val col: Int, val raw: String)

private fun columnLetters(col: Int): String {
    var n = col
    val out = StringBuilder()
    do {
        out.append('A' + n % 26)
        n = n / 26 - 1
    } while (n >= 0)
    return out.reverse().toString()
}

@Composable
private fun CellEditDialog(target: EditTarget, onDismiss: () -> Unit, onStructure: (column: Boolean, failed: (String) -> Unit) -> Unit, onSave: (String, (String) -> Unit) -> Unit) {
    var text by remember(target) { mutableStateOf(target.raw) }
    var failed by remember(target) { mutableStateOf<String?>(null) }
    var saving by remember(target) { mutableStateOf(false) }
    val typed = text != target.raw
    val leave = rememberLeaveTyped(typed, saving, onDismiss)
    AlertDialog(
        onDismissRequest = leave,
        title = { Text(stringResource(R.string.suite_sheet_edit_title, columnLetters(target.col) + (target.row + 1)), style = HqType.BodyBold, color = Mts.Ink) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(text, { text = it; failed = null }, singleLine = true, modifier = Modifier.fillMaxWidth(), keyboardOptions = HqKeyboard.Plain)
                failed?.let { Text(it, style = HqType.BodySm, color = Mts.Amber) }
                // Structure: the header row has no "row below" that means anything to a person, so it only offers a column.
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (target.row > 0) TextButton({ saving = true; onStructure(false) { why -> saving = false; failed = why } }, Modifier.heightIn(min = 48.dp), enabled = !saving && !typed) {
                        Text(stringResource(R.string.suite_sheet_add_row), style = HqType.BodySmBold, color = Mts.BrandBlue)
                    }
                    TextButton({ saving = true; onStructure(true) { why -> saving = false; failed = why } }, Modifier.heightIn(min = 48.dp), enabled = !saving && !typed) {
                        Text(stringResource(R.string.suite_sheet_add_column), style = HqType.BodySmBold, color = Mts.BrandBlue)
                    }
                }
            }
        },
        confirmButton = {
            TextButton(
                onClick = { saving = true; onSave(text) { why -> saving = false; failed = why } },
                enabled = !saving && typed,
                modifier = Modifier.heightIn(min = 48.dp),
            ) { Text(stringResource(R.string.suite_sheet_save), style = HqType.BodyBold, color = Mts.BrandBlue) }
        },
        dismissButton = { TextButton(leave, Modifier.heightIn(min = 48.dp)) { Text(stringResource(R.string.suite_sheet_cancel), style = HqType.BodyBold, color = Mts.InkMuted) } },
        containerColor = Mts.Surface100,
    )
}

/** True when every filled cell under the heading is a number. */
internal fun isNumberColumn(cells: List<SheetCell>): Boolean = cells.any { it.number } && cells.all { it.number || it.text.isBlank() }

@Composable
internal fun SheetGrid(view: SheetView, editable: Boolean, onEdit: (row: Int, col: Int, cell: SheetCell) -> Unit) {
    val summary = view.text
    val columns = view.rows.maxOfOrNull { it.size } ?: 0
    BlockFrame(Modifier.semantics { contentDescription = summary }) {
        val across = rememberScrollState()
        Box {
            GridLayout(columns, Modifier.horizontalScroll(across)) {
                // A heading sits over its numbers, not at the other side of the column.
                val numbers = (0 until columns).map { c -> view.row0 == 0 && isNumberColumn(view.rows.drop(1).mapNotNull { it.getOrNull(c) }) }
                view.rows.forEachIndexed { r, row ->
                    val header = r == 0 && view.row0 == 0
                    for (c in 0 until columns) {
                        val cell = row.getOrNull(c) ?: SheetCell("", false, false, false)
                        GridCell(
                            cell, header, numbers[c],
                            Modifier.background(if (header) Mts.Surface100 else Mts.Surface000),
                            if (editable) ({ onEdit(view.row0 + r, view.col0 + c, cell) }) else null,
                        )
                    }
                }
            }
            // A last column cut at the edge can read as a whole number that is wrong, so the edge fades while there is more.
            if (across.canScrollForward) RightFade()
        }
        if (editable) {
            Text(stringResource(R.string.suite_sheet_edit_hint), style = HqType.Caption, color = Mts.InkMuted, modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp))
        }
        val shown = view.rows.size
        if (view.rowCount > shown + view.row0) {
            Text(
                stringResource(R.string.suite_sheet_more, shown, view.rowCount),
                style = HqType.Caption, color = Mts.InkMuted, modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
            )
        }
    }
}

/** Cells row by row: each column as wide as its widest cell, each row as high as its tallest, so a name on two lines keeps its own numbers beside it. */
@Composable
private fun GridLayout(columns: Int, modifier: Modifier, cells: @Composable () -> Unit) {
    Layout(cells, modifier) { all, _ ->
        if (columns == 0) return@Layout layout(0, 0) {}
        val rows = all.chunked(columns)
        val widths = (0 until columns).map { c -> rows.maxOf { it[c].maxIntrinsicWidth(Constraints.Infinity) }.coerceIn(CellMinWidth.roundToPx(), CellMaxWidth.roundToPx()) }
        val heights = rows.map { row -> row.indices.maxOf { c -> row[c].minIntrinsicHeight(widths[c]) } }
        val placed = rows.mapIndexed { r, row -> row.mapIndexed { c, cell -> cell.measure(Constraints.fixed(widths[c], heights[r])) } }
        layout(widths.sum(), heights.sum()) {
            var y = 0
            placed.forEachIndexed { r, row ->
                var x = 0
                row.forEachIndexed { c, cell -> cell.place(x, y); x += widths[c] }
                y += heights[r]
            }
        }
    }
}

@Composable
private fun GridCell(cell: SheetCell, header: Boolean, numbers: Boolean, modifier: Modifier, onLongPress: (() -> Unit)?) {
    val press = if (onLongPress == null) Modifier else Modifier.combinedClickable(onLongClickLabel = stringResource(R.string.suite_sheet_edit_label), onLongClick = onLongPress, onClick = {})
    Box(modifier.then(press).heightIn(min = 40.dp).padding(horizontal = 12.dp, vertical = 8.dp), contentAlignment = if (if (header) numbers else cell.number) Alignment.CenterEnd else Alignment.CenterStart) {
        // A press and hold on a cell edits it, so the cell's text is not selectable.
        DisableSelection {
            Text(
                cell.text,
                style = if (header) HqType.BodySmBold else HqType.BodySm,
                color = if (cell.error) Mts.Amber else Mts.Ink,
                maxLines = 2, overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

/** A `tile` block: a label over one big number, asked of hq like a sheet. Draws nothing when the number is not available. */
@Composable
fun TileBlockView(block: Block.Tile) {
    val path = LocalNotePath.current
    val fixed = SheetFixture.tile
    if (path == null && fixed == null) return
    val client = HqServices.get(LocalContext.current).client
    val revision = LocalBlocksRevision.current?.intValue
    val loaded by produceState<TileView?>(fixed, path, block.index, revision) {
        if (fixed == null && path != null) value = runCatching { client.suiteTile(path, block.index) }.getOrNull()
    }
    val tile = loaded ?: return
    BlockFrame {
        Column(Modifier.padding(horizontal = 16.dp, vertical = 12.dp).semantics { contentDescription = "${tile.label} ${tile.text}" }) {
            Text(tile.label, style = HqType.BodySm, color = Mts.InkMuted)
            Text(tile.text, style = HqType.H2, color = Mts.Ink)
        }
    }
}

/**
 * A `plot` block: hq computes the chart (labels and values from the sheet range) and this draws it with the same chart card the
 * chat uses. A plot hq cannot draw says why, in plain words, as the chat's chart does.
 */
@Composable
fun PlotBlockView(block: Block.Plot, onOpen: (ChartSpec) -> Unit) {
    val path = LocalNotePath.current
    val fixed = SheetFixture.plot
    if (path == null && fixed == null) return
    val client = HqServices.get(LocalContext.current).client
    val revision = LocalBlocksRevision.current?.intValue
    val loaded by produceState<Result<String>?>(fixed?.let { Result.success(it) }, path, block.index, revision) {
        if (fixed == null && path != null) value = runCatching { client.suitePlot(path, block.index) }
    }
    val json = loaded ?: return
    json.fold(
        { text ->
            when (val parsed = Charts.parse(text)) {
                is ChartParse.Ok -> ChartCard(parsed.spec) { onOpen(parsed.spec) }
                is ChartParse.Bad -> ChartErrorCard(parsed.reason, block.info)
            }
        },
        { ChartErrorCard(stringResource(R.string.suite_plot_failed), block.info) },
    )
}
