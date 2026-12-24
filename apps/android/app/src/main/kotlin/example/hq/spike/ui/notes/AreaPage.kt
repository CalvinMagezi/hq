package example.hq.spike.ui.notes

import androidx.annotation.StringRes
import androidx.compose.foundation.background
import androidx.compose.foundation.border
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
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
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
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.NoteSource
import example.hq.spike.data.Topic
import example.hq.spike.data.TopicNote
import example.hq.spike.data.TopicRef
import example.hq.spike.ui.chat.SheetFrame
import example.hq.spike.ui.chat.Spinner
import example.hq.spike.ui.chat.blocks.NoteRefs
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import example.hq.spike.ui.theme.HqKeyboard

// A topic seen from the Vault (board V-Phone-Area), the chips that open it (V-Phone-Note, V-Phone-Folder) and the sheet that adds a note or a folder to one.

/** A topic on a note, a folder or the home: "# tag", ringed in blue, and it opens the topic's page. */
@Composable
internal fun TopicChip(ref: TopicRef, onOpen: () -> Unit) {
    val said = stringResource(R.string.vault_topic_chip_label, ref.name.ifBlank { ref.tag })
    val label = "#" + ref.tag.ifBlank { ref.name }
    Box(
        Modifier.heightIn(min = 48.dp).clickable(role = Role.Button, onClick = onOpen).semantics(mergeDescendants = true) { contentDescription = said },
        contentAlignment = Alignment.Center,
    ) {
        Text(
            label, style = HqType.BodySmBold, color = Mts.BrandBlue, maxLines = 1, overflow = TextOverflow.Ellipsis,
            modifier = Modifier.widthIn(max = 220.dp).clip(CircleShape).border(1.dp, Mts.BrandBlue, CircleShape).padding(horizontal = 14.dp, vertical = 9.dp),
        )
    }
}

/** "Add to a topic": drawn beside the topic chips only while Topics is on. */
@Composable
internal fun AddTopicChip(onClick: () -> Unit) {
    Box(Modifier.heightIn(min = 48.dp).clickable(role = Role.Button, onClick = onClick), contentAlignment = Alignment.Center) {
        Row(
            Modifier.heightIn(min = 40.dp).clip(CircleShape).border(1.dp, Mts.Line, CircleShape).padding(horizontal = 14.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(HqIcons.Plus, null, Modifier.size(16.dp), tint = Mts.InkMuted)
            Text(stringResource(R.string.vault_topic_add), style = HqType.BodySmBold, color = Mts.Ink, maxLines = 1)
        }
    }
}

/** Under a folder's path: the topics it is in, and Add to a topic. Nothing when Topics is off ([topics] null) and nothing for the Vault's own root, which cannot be given a topic. */
@OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)
@Composable
internal fun FolderTopicChips(path: String, topics: List<TopicRef>?, actions: NotesActions) {
    if (topics == null) return
    androidx.compose.foundation.layout.FlowRow(Modifier.fillMaxWidth().padding(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        topics.forEach { t -> TopicChip(t) { actions.onOpenTopic(t) } }
        if (path != VaultNav.ROOT) AddTopicChip { actions.onTopicPick(path, true) }
    }
}

@StringRes
private fun sourceWords(source: NoteSource): Int = when (source) {
    NoteSource.Task -> R.string.vault_area_source_task
    NoteSource.Folder -> R.string.vault_area_source_folder
    NoteSource.Owner -> R.string.vault_area_source_owner
}

/** The topic page in the Vault: where it stands, its notes and folders, and the way into its chat. */
@Composable
internal fun AreaPage(ui: NotesUi, actions: NotesActions, onChat: (TopicRef) -> Unit) {
    val ref = (ui.top as? NotesRoute.Topic)?.ref ?: return
    val area = ui.area?.takeIf { it.ref.id == ref.id }
    Column(Modifier.fillMaxSize()) {
        TopBar((area?.ref ?: ref).name.ifBlank { "#" + ref.tag }, "#" + ref.tag, actions.onBack)
        when (area?.phase ?: AreaPhase.Loading) {
            AreaPhase.Loading -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { Spinner(32) }
            AreaPhase.Gone -> Text(stringResource(R.string.vault_area_gone), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(16.dp))
            AreaPhase.Failed -> Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(stringResource(R.string.topic_failed), style = HqType.BodySm, color = Mts.InkMuted)
                Box(Modifier.heightIn(min = 48.dp).clip(CircleShape).clickable(role = Role.Button, onClick = actions.onAreaRetry).padding(horizontal = 4.dp), contentAlignment = Alignment.CenterStart) {
                    Text(stringResource(R.string.topic_retry), style = HqType.BodySmBold, color = Mts.BrandBlue)
                }
            }
            AreaPhase.Ready -> if (area != null) AreaBody(area, actions, onChat)
        }
    }
}

@Composable
private fun AreaBody(area: AreaView, actions: NotesActions, onChat: (TopicRef) -> Unit) {
    val folders = area.detail?.folders.orEmpty()
    LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 96.dp)) {
        area.detail?.summary?.let { line ->
            item {
                Column(Modifier.padding(start = 16.dp, top = 12.dp, end = 16.dp).fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(Mts.Surface100).padding(12.dp)) {
                    Text(stringResource(R.string.topic_where_it_stands), style = HqType.BodySmBold, color = Mts.Ink)
                    Text(line, style = HqType.BodySm, color = Mts.InkMuted)
                }
            }
        }
        item { SectionLabel(stringResource(R.string.vault_area_notes), area.total) }
        if (area.partial) item { Text(stringResource(R.string.vault_area_partial), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp)) }
        if (area.notes.isEmpty()) item { Text(stringResource(R.string.vault_area_empty), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) }
        items(area.notes, key = { "n:" + it.path }) { n -> AreaNoteRow(n, { actions.onOpenNote(n.path) }, { actions.onRemoveNote(n.path) }) }
        if (area.notes.size < area.total) item {
            Box(Modifier.fillMaxWidth().heightIn(min = 56.dp).clickable(enabled = !area.paging, role = Role.Button, onClick = actions.onAreaMore), contentAlignment = Alignment.Center) {
                if (area.paging) Spinner(24) else Text(stringResource(R.string.vault_area_more), style = HqType.BodySmBold, color = Mts.BrandBlue)
            }
        }
        if (folders.isNotEmpty()) {
            item { SectionLabel(stringResource(R.string.vault_area_folders), folders.size) }
            items(folders, key = { "f:" + it }) { f -> AreaFolderRow(f, { actions.onOpenFolder(f) }, { actions.onUnbindFolder(f) }) }
        }
        item { SectionLabel(stringResource(R.string.vault_area_from_chat)) }
        item { AreaChatRow(area.detail?.topic, area.ref) { onChat(area.ref) } }
    }
}

@Composable
private fun AreaNoteRow(note: TopicNote, onOpen: () -> Unit, onRemove: () -> Unit) {
    val name = note.title.ifBlank { NoteRefs.title(note.path) }
    val said = stringResource(R.string.vault_area_remove_note, name)
    val how = stringResource(sourceWords(note.source))
    Row(
        Modifier.fillMaxWidth().drawBehind { drawLine(Mts.Hairline, Offset(0f, size.height), Offset(size.width, size.height), 1.dp.toPx()) }.padding(start = 16.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f).heightIn(min = 56.dp).clickable(role = Role.Button, onClick = onOpen).padding(vertical = 10.dp), verticalArrangement = Arrangement.Center) {
            Text(name, style = HqType.BodyBold, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(listOf(NoteRefs.folderTrail(note.path), how).filter { it.isNotBlank() }.joinToString(" · "), style = HqType.Caption, color = Mts.InkMuted, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        Text(NoteTime.short(note.mtime), style = HqType.Caption, color = Mts.InkMuted)
        Box(Modifier.heightIn(min = 48.dp).clickable(role = Role.Button, onClick = onRemove).semantics { contentDescription = said }.padding(horizontal = 12.dp), contentAlignment = Alignment.Center) {
            Text(stringResource(R.string.vault_area_remove), style = HqType.BodySmBold, color = Mts.BrandBlue)
        }
    }
}

@Composable
private fun AreaFolderRow(path: String, onOpen: () -> Unit, onUnbind: () -> Unit) {
    val name = path.removePrefix(VaultNav.ROOT + "/")
    val said = stringResource(R.string.vault_area_unbind_folder, name)
    Row(
        Modifier.fillMaxWidth().drawBehind { drawLine(Mts.Hairline, Offset(0f, size.height), Offset(size.width, size.height), 1.dp.toPx()) }.padding(start = 16.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(Modifier.weight(1f).heightIn(min = 56.dp).clickable(role = Role.Button, onClick = onOpen), horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(HqIcons.Folder, null, Modifier.size(22.dp), tint = Mts.Ink)
            Text(name, style = HqType.BodyBold, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        Box(Modifier.heightIn(min = 48.dp).clickable(role = Role.Button, onClick = onUnbind).semantics { contentDescription = said }.padding(horizontal = 12.dp), contentAlignment = Alignment.Center) {
            Text(stringResource(R.string.vault_area_unbind), style = HqType.BodySmBold, color = Mts.BrandBlue)
        }
    }
}

/** The way from the Vault into the topic's own messages: they live in the chat, so this opens the topic there. */
@Composable
private fun AreaChatRow(topic: Topic?, ref: TopicRef, onClick: () -> Unit) {
    val count = topic?.messageCount ?: 0
    Row(
        Modifier.fillMaxWidth().heightIn(min = 56.dp).clickable(role = Role.Button, onClick = onClick).padding(horizontal = 16.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(stringResource(R.string.vault_area_open_chat), style = HqType.BodyBold, color = Mts.Ink, maxLines = 1)
            if (count > 0) Text(pluralStringResource(R.plurals.topic_messages, count, count), style = HqType.Caption, color = Mts.InkMuted, maxLines = 1)
        }
        Icon(HqIcons.ChevronRight, stringResource(R.string.vault_topic_chip_label, ref.name.ifBlank { ref.tag }), Modifier.size(20.dp), tint = Mts.InkMuted)
    }
}

// ---------------------------------------------------------------- the sheet

/** Puts the note, or the folder, in a topic: the open topics to choose from, or a new name. A folder's notes all belong to the topic from then on. */
@Composable
internal fun TopicPickSheet(pick: TopicPick, actions: NotesActions) {
    SheetFrame(actions.onTopicPickClose, top = 160.dp) {
        Text(stringResource(if (pick.folder) R.string.vault_topic_pick_folder else R.string.vault_topic_pick_note), style = HqType.H2, color = Mts.Ink, modifier = Modifier.padding(start = 16.dp, end = 16.dp, bottom = 4.dp))
        if (pick.folder) Text(stringResource(R.string.vault_topic_pick_folder_note), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(start = 16.dp, end = 16.dp, bottom = 8.dp))
        val topics = pick.topics
        LazyColumn(Modifier.fillMaxWidth().weight(1f)) {
            if (pick.failed) {
                item { Text(stringResource(R.string.vault_topic_pick_failed), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(16.dp)) }
            } else if (topics == null) {
                item { Box(Modifier.fillMaxWidth().padding(24.dp), contentAlignment = Alignment.Center) { Spinner(28) } }
            } else if (topics.isEmpty()) {
                item { Text(stringResource(R.string.vault_topic_pick_none), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(16.dp)) }
            } else {
                items(topics, key = { it.id }) { t -> PickRow(t, !pick.busy) { actions.onTopicChoose(t.id) } }
            }
        }
        NewTopicField(pick.busy, actions.onTopicCreate)
    }
}

@Composable
private fun PickRow(topic: Topic, enabled: Boolean, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 56.dp).clickable(enabled = enabled, role = Role.Button, onClick = onClick).padding(horizontal = 24.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Text("#" + topic.tag.ifBlank { topic.name }, style = HqType.BodySmBold, color = Mts.BrandBlue, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.widthIn(max = 140.dp))
        Text(topic.name, style = HqType.Body, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
    }
}

@Composable
private fun NewTopicField(busy: Boolean, onCreate: (String) -> Unit) {
    var name by remember { mutableStateOf("") }
    val ready = AreaRules.nameOk(name) && !busy
    val shape = RoundedCornerShape(24.dp)
    Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 12.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
        BasicTextField(
            value = name, onValueChange = { name = it }, singleLine = true, textStyle = HqType.Body.copy(color = Mts.Ink), cursorBrush = SolidColor(Mts.Ink),
            modifier = Modifier.weight(1f).heightIn(min = 48.dp).clip(shape).background(Mts.Surface000).border(1.dp, Mts.Line, shape).padding(horizontal = 16.dp, vertical = 11.dp),
            decorationBox = { inner -> Box { if (name.isEmpty()) Text(stringResource(R.string.vault_topic_new_hint), style = HqType.Body, color = Mts.InkMuted, maxLines = 1, overflow = TextOverflow.Ellipsis); inner() } },
            keyboardOptions = HqKeyboard.Sentences,
        )
        Box(
            Modifier.heightIn(min = 48.dp).clip(CircleShape).background(if (ready) Mts.BrandGreen else Mts.Surface200).clickable(enabled = ready, role = Role.Button) { onCreate(name) }.padding(horizontal = 20.dp),
            contentAlignment = Alignment.Center,
        ) { Text(stringResource(R.string.vault_topic_create), style = HqType.BodySmBold, color = if (ready) Mts.OnGreen else Mts.InkMuted) }
    }
}
