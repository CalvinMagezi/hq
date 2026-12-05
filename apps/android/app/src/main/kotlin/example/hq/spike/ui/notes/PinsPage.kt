package example.hq.spike.ui.notes

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.HqClient.NoteItem
import example.hq.spike.ui.chat.blocks.NoteRefs
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

/** Every pinned note, grouped by project (or top folder), each with Unpin. The home shows only the first few. */
@Composable
internal fun PinsPage(ui: NotesUi, actions: NotesActions) {
    val groups = remember(ui.pinned) { VaultNav.pinGroups(ui.pinned) }
    Column(Modifier.fillMaxSize()) {
        TopBar(stringResource(R.string.vault_pins_title), null, actions.onBack)
        if (ui.pinned.isEmpty()) {
            Text(stringResource(R.string.vault_pins_empty), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(16.dp))
            return@Column
        }
        LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 96.dp)) {
            groups.forEach { g ->
                item(key = "group:${g.folder}") { SectionLabel(g.folder ?: stringResource(R.string.vault_pins_top), g.notes.size) }
                items(g.notes, key = { it.path }) { PinRow(it, { actions.onOpenNote(it.path) }, { actions.onUnpin(it.path) }) }
            }
        }
    }
}

@Composable
private fun PinRow(item: NoteItem, onOpen: () -> Unit, onUnpin: () -> Unit) {
    val name = item.title.ifBlank { NoteRefs.title(item.path) }
    val said = stringResource(R.string.vault_pins_unpin_note, name)
    Row(
        Modifier.fillMaxWidth().drawBehind { drawLine(Mts.Hairline, Offset(0f, size.height), Offset(size.width, size.height), 1.dp.toPx()) }.padding(start = 16.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f).heightIn(min = 56.dp).clickable(role = Role.Button, onClick = onOpen).padding(vertical = 10.dp), verticalArrangement = Arrangement.Center) {
            Text(name, style = HqType.BodyBold, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
            val trail = NoteRefs.folderTrail(item.path)
            if (trail.isNotBlank()) Text(trail, style = HqType.Caption, color = Mts.InkMuted, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        Box(Modifier.heightIn(min = 48.dp).clickable(role = Role.Button, onClick = onUnpin).semantics { contentDescription = said }.padding(horizontal = 12.dp), contentAlignment = Alignment.Center) {
            Text(stringResource(R.string.vault_pins_unpin), style = HqType.BodySmBold, color = Mts.BrandBlue)
        }
    }
}
