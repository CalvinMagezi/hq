package example.hq.spike.ui.helpers

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.shell.rememberWords
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import example.hq.spike.ui.theme.HqKeyboard

private const val CHIP_NAME_LINES = 1

/** Every helper that can really start from here: what the chosen computer has installed. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun WhichHelper(form: StartForm, actions: HelpersActions) {
    val w = rememberWords()
    val shape = RoundedCornerShape(12.dp)
    val choices = HelperWords.startChoices(form)
    // No heading over nothing: a computer that cannot be reached has no helpers to pick from.
    if (choices.isNotEmpty()) Caps(stringResource(R.string.helpers_which_helper))
    if (choices.isNotEmpty()) FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        choices.forEach { key ->
            val label = HelperWords.agentName(w, key)
            val on = form.harness == key
            Box(
                Modifier.heightIn(min = 48.dp).clip(shape).background(Mts.Surface100).border(1.dp, if (on) Mts.BrandGreen else Mts.Line, shape)
                    .clickable(role = Role.RadioButton, onClickLabel = label) { actions.onHarness(key) }.padding(horizontal = 16.dp, vertical = 12.dp),
                contentAlignment = Alignment.CenterStart,
            ) { Text(label, style = HqType.BodyBold, color = Mts.Ink, maxLines = CHIP_NAME_LINES) }
        }
    }
    if (form.host != null && form.chosenAgents().isEmpty()) {
        Text(stringResource(R.string.helpers_agents_none), style = HqType.BodySm, color = Mts.Amber)
    }
}

/** A note, a task or a repository the helper starts connected to. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun AttachChoices(form: StartForm, actions: HelpersActions) {
    Caps(stringResource(R.string.helpers_attach_title))
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        AttachKind.entries.forEach { AttachChip(it, form, actions) }
    }
    form.picking?.let { AttachPicker(it, form, actions) }
}

@Composable
private fun AttachChip(kind: AttachKind, form: StartForm, actions: HelpersActions) {
    val shape = RoundedCornerShape(12.dp)
    val attached = form.attached(kind)
    val label = attached?.title ?: stringResource(kindWords(kind))
    val border = if (attached != null || form.picking == kind) Mts.BrandGreen else Mts.Line
    Row(
        Modifier.heightIn(min = 48.dp).clip(shape).background(Mts.Surface100).border(1.dp, border, shape)
            .clickable(role = Role.Button, onClickLabel = label) { if (attached != null) actions.onAttachClear(kind) else actions.onAttachOpen(kind) }.padding(horizontal = 14.dp, vertical = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(label, style = HqType.BodySmBold, color = Mts.Ink, maxLines = CHIP_NAME_LINES, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
        if (attached != null) Icon(HqIcons.Close, stringResource(R.string.helpers_attach_remove, attached.title), Modifier.size(16.dp), tint = Mts.InkMuted)
    }
}

@Composable
private fun AttachPicker(kind: AttachKind, form: StartForm, actions: HelpersActions) {
    val shape = RoundedCornerShape(12.dp)
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Box(Modifier.fillMaxWidth().heightIn(min = 48.dp).clip(shape).background(Mts.Surface000).border(1.dp, Mts.Line, shape).padding(horizontal = 16.dp, vertical = 12.dp)) {
            if (form.pickQuery.isEmpty()) Text(stringResource(hintWords(kind)), style = HqType.Body, color = Mts.InkMuted)
            BasicTextField(form.pickQuery, actions.onAttachQuery, Modifier.fillMaxWidth(), textStyle = HqType.Body.copy(color = Mts.Ink), cursorBrush = SolidColor(Mts.Ink), singleLine = true, keyboardOptions = HqKeyboard.Search, keyboardActions = HqKeyboard.searchActions())
        }
        if (form.pickQuery.isNotBlank() && form.pickResults.isEmpty()) Text(stringResource(R.string.helpers_attach_none), style = HqType.BodySm, color = Mts.InkMuted)
        form.pickResults.forEach { found ->
            Text(
                found.title, style = HqType.BodySmBold, color = Mts.Ink, maxLines = CHIP_NAME_LINES, overflow = TextOverflow.Ellipsis,
                modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp).clip(shape).background(Mts.Surface100)
                    .clickable(role = Role.Button) { actions.onAttachPick(kind, found) }.padding(horizontal = 16.dp, vertical = 14.dp),
            )
        }
    }
}

private fun kindWords(kind: AttachKind) = when (kind) {
    AttachKind.Note -> R.string.helpers_attach_note
    AttachKind.Task -> R.string.helpers_attach_task
    AttachKind.Repo -> R.string.helpers_attach_repo
}

private fun hintWords(kind: AttachKind) = when (kind) {
    AttachKind.Note -> R.string.helpers_attach_search_notes
    AttachKind.Task -> R.string.helpers_attach_search_tasks
    AttachKind.Repo -> R.string.helpers_attach_repo_hint
}
