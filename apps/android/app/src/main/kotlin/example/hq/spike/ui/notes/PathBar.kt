package example.hq.spike.ui.notes

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.ui.chat.NoteSheet
import example.hq.spike.ui.chat.SheetFrame
import example.hq.spike.ui.chat.Spinner
import example.hq.spike.ui.chat.blocks.IconAction
import example.hq.spike.ui.chat.blocks.NoteRefs
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import example.hq.spike.ui.theme.HqKeyboard

// The path bar, its down-arrow sheet, Move this note, the sort chips and the previous/next row. The rules are in [VaultNav].

/**
 * Where a folder or note page is in the Vault, one name per folder; each name opens that folder. A long path shows the first
 * name, `…` and the last, and `…` lists the ones between. Back keeps meaning "where I came from": nothing here changes it.
 */
@Composable
internal fun PathBar(folder: String, lastIsCurrent: Boolean, onOpen: (String) -> Unit, onSheet: () -> Unit) {
    val vault = stringResource(R.string.place_notes)
    val all = remember(folder, vault) { VaultNav.crumbs(folder, vault) }
    if (all.isEmpty()) return
    val items = remember(all, lastIsCurrent) { VaultNav.bar(all, lastIsCurrent) }
    Row(Modifier.fillMaxWidth().padding(start = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Row(Modifier.weight(1f).horizontalScroll(rememberScrollState()), verticalAlignment = Alignment.CenterVertically) {
            items.forEachIndexed { i, item ->
                if (i > 0) Icon(HqIcons.ChevronRight, null, Modifier.size(16.dp), tint = Mts.InkMuted)
                when (item) {
                    is BarItem.Name -> NameChip(item.crumb.name, stringResource(if (item.current) R.string.vault_path_here else R.string.vault_path_open, item.crumb.name), item.current) { onOpen(item.crumb.folder) }
                    is BarItem.Gap -> {
                        var open by remember { mutableStateOf(false) }
                        Box {
                            NameChip("…", stringResource(R.string.vault_path_middle), false) { open = true }
                            DropdownMenu(open, { open = false }) {
                                item.hidden.forEach { c ->
                                    DropdownMenuItem({ Text(c.name, style = HqType.Body, color = Mts.Ink) }, { open = false; onOpen(c.folder) }, Modifier.heightIn(min = 48.dp))
                                }
                            }
                        }
                    }
                }
            }
        }
        IconAction(HqIcons.ChevronDown, stringResource(R.string.vault_path_sheet), iconSize = 20.dp, onClick = onSheet)
    }
}

@Composable
private fun NameChip(text: String, description: String, current: Boolean, onClick: () -> Unit) {
    Box(
        Modifier.heightIn(min = 48.dp).clip(RoundedCornerShape(12.dp))
            .then(if (current) Modifier else Modifier.clickable(role = Role.Button, onClick = onClick))
            .semantics(mergeDescendants = true) { contentDescription = description }
            .padding(horizontal = 8.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text, style = if (current) HqType.BodySmBold else HqType.BodySm, color = if (current) Mts.Ink else Mts.BrandBlue,
            maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.widthIn(max = 160.dp),
        )
    }
}

// ---------------------------------------------------------------- the sheet

/**
 * The down arrow: the folders above this place with how many notes each holds, the folders beside it, and (on a note) Move this note.
 * [folder] is the note's folder, or the folder page's own folder; [note] is set only on a note page.
 */
@Composable
internal fun PathSheet(view: PathSheetView, folder: String, note: NoteSheet?, actions: NotesActions) {
    SheetFrame({ actions.onPathSheet(false) }, top = 160.dp) {
        if (view.moving && note != null) MoveBody(view, folder, note, actions) else PathBody(view, folder, note != null, actions)
    }
}

@Composable
private fun ColumnScope.PathBody(view: PathSheetView, folder: String, isNote: Boolean, actions: NotesActions) {
    val vault = stringResource(R.string.place_notes)
    val chain = remember(folder, vault) { VaultNav.crumbs(folder, vault) }
    val beside = remember(folder, view.counts) { view.counts?.let { VaultNav.siblings(folder, it.keys) }.orEmpty() }
    Text(stringResource(R.string.vault_sheet_title), style = HqType.H2, color = Mts.Ink, modifier = Modifier.padding(start = 16.dp, end = 16.dp, bottom = 8.dp))
    LazyColumn(Modifier.fillMaxWidth().weight(1f)) {
        itemsIndexed(chain, key = { _, c -> c.folder }) { i, c ->
            val here = !isNote && i == chain.lastIndex
            SheetFolderRow(c.name, view.counts?.get(c.folder), depth = i, selected = here) { actions.onPathSheet(false); actions.onOpenFolder(c.folder) }
        }
        if (view.failed) item { Text(stringResource(R.string.vault_sheet_failed), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(16.dp)) }
        else if (view.counts == null) item {
            Row(Modifier.padding(16.dp), horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                Spinner(20); Text(stringResource(R.string.vault_sheet_counting), style = HqType.BodySm, color = Mts.InkMuted)
            }
        }
        if (beside.isNotEmpty()) {
            item { Text(stringResource(R.string.vault_sheet_beside), style = HqType.Group, color = Mts.InkMuted, modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 16.dp, bottom = 4.dp)) }
            items(beside, key = { it }) { f ->
                SheetFolderRow(f.substringAfterLast('/'), view.counts?.get(f), depth = (chain.size - 1).coerceAtLeast(0), selected = false) { actions.onPathSheet(false); actions.onOpenFolder(f) }
            }
        }
        if (isNote) item {
            Row(
                Modifier.padding(top = 8.dp).fillMaxWidth().heightIn(min = 56.dp).clickable(role = Role.Button, onClick = actions.onMoveStart).padding(horizontal = 24.dp),
                horizontalArrangement = Arrangement.spacedBy(16.dp), verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(HqIcons.Folder, null, Modifier.size(24.dp), tint = Mts.BrandBlue)
                Text(stringResource(R.string.vault_move_note), style = HqType.BodyBold, color = Mts.BrandBlue, modifier = Modifier.weight(1f))
                Icon(HqIcons.ChevronRight, null, Modifier.size(20.dp), tint = Mts.InkMuted)
            }
        }
    }
}

@Composable
private fun SheetFolderRow(name: String, count: Int?, depth: Int, selected: Boolean, onClick: () -> Unit) {
    Row(
        Modifier.padding(start = 8.dp + (depth.coerceAtMost(MAX_INDENT) * 12).dp, end = 8.dp).fillMaxWidth().heightIn(min = 56.dp).clip(RoundedCornerShape(16.dp))
            .then(if (selected) Modifier.background(Mts.Surface200) else Modifier.clickable(role = Role.Button, onClick = onClick))
            .padding(horizontal = 16.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(16.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(HqIcons.Folder, null, Modifier.size(24.dp), tint = Mts.Ink)
        Text(name, style = HqType.BodyBold, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
        if (count != null) Text("$count", style = HqType.BodySm, color = Mts.InkMuted)
        if (selected) Icon(HqIcons.Check, null, Modifier.size(22.dp), tint = Mts.BrandGreen) else Icon(HqIcons.ChevronRight, null, Modifier.size(20.dp), tint = Mts.InkMuted)
    }
}

private const val MAX_INDENT = 6

// ---------------------------------------------------------------- move

/** Folders a note cannot be moved into: HQ's own `_` folders. */
internal fun movableFolders(all: Collection<String>, current: String, find: String): List<String> =
    all.filter { f -> f != current && f.split('/').none { it.startsWith("_") } && (find.isBlank() || f.removePrefix("Notebooks/").contains(find.trim(), ignoreCase = true)) }

@Composable
private fun ColumnScope.MoveBody(view: PathSheetView, folder: String, note: NoteSheet, actions: NotesActions) {
    // Back steps back inside the sheet before it closes the sheet.
    BackHandler(onBack = actions.onMoveBack)
    val vault = stringResource(R.string.place_notes)
    val pick = view.pick
    if (pick != null) {
        val name = note.title.ifBlank { NoteRefs.title(note.path) }
        val place = if (pick.folder == VaultNav.ROOT) vault else pick.folder.removePrefix("Notebooks/").replace("/", " › ")
        Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(stringResource(R.string.vault_move_ask, name, place), style = HqType.H2, color = Mts.Ink)
            val n = pick.referrers
            val line = if (n == null) stringResource(R.string.vault_move_checking) else if (n == 0) stringResource(R.string.vault_move_no_links) else pluralStringResource(R.plurals.vault_move_links, n, n)
            Text(line, style = HqType.BodySm, color = Mts.InkMuted)
            Row(Modifier.padding(top = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.heightIn(min = 48.dp).clip(CircleShape).clickable(role = Role.Button, onClick = actions.onMoveBack).padding(horizontal = 16.dp), contentAlignment = Alignment.Center) {
                    Text(stringResource(R.string.vault_move_other), style = HqType.BodySmBold, color = Mts.BrandBlue)
                }
                val ready = pick.referrers != null && !view.busy
                Box(
                    Modifier.heightIn(min = 48.dp).clip(CircleShape).background(if (ready) Mts.BrandGreen else Mts.Surface200).clickable(enabled = ready, role = Role.Button, onClick = actions.onMoveConfirm).padding(horizontal = 24.dp),
                    contentAlignment = Alignment.Center,
                ) { Text(stringResource(R.string.vault_move_go), style = HqType.BodySmBold, color = if (ready) Mts.OnGreen else Mts.InkMuted) }
            }
        }
        return
    }
    var find by remember { mutableStateOf("") }
    Row(Modifier.padding(start = 4.dp, end = 16.dp, bottom = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        IconAction(HqIcons.ArrowBack, stringResource(R.string.notify_back), iconSize = 24.dp, onClick = actions.onMoveBack)
        Text(stringResource(R.string.vault_move_to), style = HqType.H2, color = Mts.Ink)
    }
    val shape = RoundedCornerShape(24.dp)
    BasicTextField(
        value = find, onValueChange = { find = it }, singleLine = true, textStyle = HqType.Body.copy(color = Mts.Ink), cursorBrush = SolidColor(Mts.Ink),
        modifier = Modifier.padding(start = 16.dp, end = 16.dp, bottom = 8.dp).fillMaxWidth().heightIn(min = 48.dp).clip(shape).background(Mts.Surface000).border(1.dp, Mts.Line, shape).padding(horizontal = 16.dp, vertical = 11.dp),
        decorationBox = { inner -> Box { if (find.isEmpty()) Text(stringResource(R.string.notes_find_a_folder), style = HqType.Body, color = Mts.InkMuted); inner() } },
        keyboardOptions = HqKeyboard.Search,
        keyboardActions = HqKeyboard.searchActions(),
    )
    val counts = view.counts
    if (counts == null) {
        Box(Modifier.fillMaxWidth().padding(24.dp), contentAlignment = Alignment.Center) { if (view.failed) Text(stringResource(R.string.vault_sheet_failed), style = HqType.BodySm, color = Mts.InkMuted) else Spinner(28) }
        return
    }
    val shown = remember(counts, folder, find) { movableFolders(counts.keys, folder, find) }
    LazyColumn(Modifier.fillMaxWidth().weight(1f)) {
        items(shown, key = { it }) { f ->
            val depth = f.removePrefix("Notebooks").count { it == '/' }
            SheetFolderRow(if (f == VaultNav.ROOT) vault else f.substringAfterLast('/'), counts[f], depth = depth, selected = false) { actions.onMovePick(f) }
        }
    }
}

// ---------------------------------------------------------------- sort and previous/next

/** Newest first or A to Z for a folder page. It also orders previous and next on a note. */
@Composable
internal fun SortRow(sort: FolderSort, onSort: (FolderSort) -> Unit) {
    val label = stringResource(R.string.vault_sort_label)
    Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp).semantics { contentDescription = label }, horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
        SortChip(stringResource(R.string.vault_sort_newest), sort == FolderSort.Newest) { onSort(FolderSort.Newest) }
        SortChip(stringResource(R.string.vault_sort_az), sort == FolderSort.AToZ) { onSort(FolderSort.AToZ) }
    }
}

@Composable
private fun SortChip(text: String, on: Boolean, onClick: () -> Unit) {
    Box(Modifier.heightIn(min = 48.dp).clickable(role = Role.RadioButton, onClick = onClick).semantics { selected = on }, contentAlignment = Alignment.Center) {
        Text(
            text, style = HqType.BodySmBold, color = if (on) Mts.Ink else Mts.InkMuted, maxLines = 1,
            modifier = Modifier.clip(CircleShape).background(if (on) Mts.Surface200 else Mts.Surface100).padding(horizontal = 16.dp, vertical = 8.dp),
        )
    }
}

/** Under a note: the one before and the one after in its folder. Each swaps this page for that note, so Back still returns to where you came from. */
@Composable
internal fun NeighbourRow(nb: Neighbours, onStep: (String) -> Unit) {
    if (!nb.any) return
    Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.weight(1f)) { nb.previous?.let { Step(it, previous = true, onStep) } }
        Box(Modifier.weight(1f), contentAlignment = Alignment.CenterEnd) { nb.next?.let { Step(it, previous = false, onStep) } }
    }
}

@Composable
private fun Step(path: String, previous: Boolean, onStep: (String) -> Unit) {
    val name = NoteRefs.title(path)
    val said = stringResource(if (previous) R.string.vault_prev_note else R.string.vault_next_note, name)
    Row(
        Modifier.heightIn(min = 48.dp).clip(RoundedCornerShape(12.dp)).clickable(role = Role.Button) { onStep(path) }.semantics(mergeDescendants = true) { contentDescription = said }.padding(horizontal = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        if (previous) Icon(HqIcons.ArrowBack, null, Modifier.size(18.dp), tint = Mts.InkMuted)
        Text(name, style = HqType.BodySm, color = Mts.BrandBlue, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.widthIn(max = 150.dp))
        if (!previous) Icon(HqIcons.ChevronRight, null, Modifier.size(18.dp), tint = Mts.InkMuted)
    }
}
