package example.hq.spike.ui.notes

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.NoteVersion
import example.hq.spike.ui.chat.SheetFrame
import example.hq.spike.ui.chat.Spinner
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

/**
 * About this note: what HQ's last change replaced, with Put it back, then every recorded version (who, when, and where its
 * review stands).
 */
@Composable
internal fun NoteAboutSheet(about: AboutView, actions: NotesActions) {
    SheetFrame(actions.onAboutClose, top = 100.dp) {
        Text(stringResource(R.string.note_about_title), style = HqType.H2, color = Mts.Ink, modifier = Modifier.padding(start = 16.dp, end = 16.dp, bottom = 8.dp))
        about.problem?.let { Text(stringResource(it), style = HqType.BodySm, color = Mts.Ink, modifier = Modifier.padding(start = 16.dp, end = 16.dp, bottom = 8.dp)) }
        val versions = about.versions
        when {
            about.failed -> Column(Modifier.padding(horizontal = 16.dp).weight(1f)) {
                Text(stringResource(R.string.note_about_failed), style = HqType.BodySm, color = Mts.InkMuted)
                SheetButton(stringResource(R.string.note_about_try_again), actions.onAboutRetry)
            }
            versions == null -> Box(Modifier.fillMaxWidth().weight(1f).padding(24.dp), contentAlignment = Alignment.TopCenter) { Spinner(28) }
            else -> {
                // By paragraph, so a long earlier text draws only what is in view.
                val before = remember(about.before) { about.before?.split("\n\n") }
                SelectionContainer(Modifier.weight(1f)) {
                    LazyColumn(Modifier.fillMaxWidth()) {
                        if (before != null) {
                            item { Heading(stringResource(R.string.note_history_earlier)) }
                            items(before) { Text(it, style = HqType.Body, color = Mts.Ink, modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp)) }
                        }
                        item { Heading(stringResource(R.string.note_about_versions)) }
                        itemsIndexed(versions, key = { _, v -> v.id }) { i, v -> VersionRow(v, AboutRules.place(i, versions.size)) }
                    }
                }
                if (about.before != null) {
                    SheetButton(stringResource(R.string.note_put_back), actions.onPutBack, Modifier.padding(horizontal = 16.dp), enabled = !about.busy)
                }
            }
        }
    }
}

@Composable
private fun Heading(text: String) {
    Text(text, style = HqType.BodySmBold, color = Mts.InkMuted, modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 12.dp, bottom = 4.dp))
}

@Composable
private fun VersionRow(v: NoteVersion, place: Int) {
    val (who, name) = AboutRules.who(v)
    val age = NoteTime.short(v.writtenAt)
    val whenWords = when (age) {
        "" -> ""
        "now" -> stringResource(R.string.age_just_now)
        else -> stringResource(R.string.helpers_ago, age)
    }
    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 6.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
        Text(stringResource(R.string.note_history_line, stringResource(place), if (name == null) stringResource(who) else stringResource(who, name), whenWords), style = HqType.Body, color = Mts.Ink)
        Text(stringResource(AboutRules.review(v)), style = HqType.Caption, color = Mts.InkMuted)
        if (v.reviewState == "disputed") v.reviewReason?.let { Text(it, style = HqType.Caption, color = Mts.InkMuted) }
    }
}

@Composable
private fun SheetButton(label: String, onClick: () -> Unit, modifier: Modifier = Modifier, enabled: Boolean = true) {
    Box(
        modifier.padding(vertical = 8.dp).fillMaxWidth().heightIn(min = 48.dp).clip(CircleShape).background(Mts.Surface200)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Text(label, style = HqType.BodySmBold, color = if (enabled) Mts.BrandBlue else Mts.InkMuted)
    }
}
