package example.hq.spike.ui.chat

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.Icon
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.FoldOffer
import example.hq.spike.data.TopicState
import example.hq.spike.ui.chat.blocks.IconAction
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.theme.HqKeyboard
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

private val PillShape = RoundedCornerShape(24.dp)
private val BarShape = RoundedCornerShape(topStart = 24.dp, topEnd = 24.dp)
private val FieldShape = RoundedCornerShape(24.dp)
private val ChooserTop = 152.dp

/**
 * A message while messages are being picked: the whole row is one checkbox, and what is inside it cannot be tapped.
 * A message that cannot be picked (off the record, or not saved yet) is dimmed and left alone.
 */
@Composable
internal fun PickableMessage(id: String, pickable: Boolean, pick: TopicPick?, onToggle: (String) -> Unit, content: @Composable () -> Unit) {
    if (pick == null) return content()
    if (!pickable) {
        Box(Modifier.alpha(0.4f).clearAndSetSemantics {}) {
            content()
            Box(Modifier.matchParentSize().pointerInput(Unit) { detectTapGestures { } })
        }
        return
    }
    val on = id in pick.ids
    val label = stringResource(R.string.topic_pick_message)
    Box(
        Modifier.fillMaxWidth().semantics(mergeDescendants = true) {
            role = Role.Checkbox
            toggleableState = if (on) ToggleableState.On else ToggleableState.Off
            contentDescription = label
            onClick { onToggle(id); true }
        },
    ) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            Box(Modifier.size(48.dp), contentAlignment = Alignment.Center) { CheckBox(on) }
            Box(Modifier.weight(1f).clearAndSetSemantics {}) { content() }
        }
        Box(Modifier.matchParentSize().pointerInput(id) { detectTapGestures { onToggle(id) } })
    }
}

@Composable
private fun CheckBox(on: Boolean) {
    val shape = RoundedCornerShape(6.dp)
    Box(
        Modifier.size(24.dp).clip(shape).background(if (on) Mts.BrandBlue else Color.Transparent).border(1.5.dp, if (on) Mts.BrandBlue else Mts.Line, shape),
        contentAlignment = Alignment.Center,
    ) { if (on) Icon(HqIcons.Check, null, Modifier.size(16.dp), tint = Mts.Surface000) }
}

@Composable
private fun BarButton(label: Int, filled: Boolean, enabled: Boolean = true, danger: Boolean = false, onClick: () -> Unit) {
    Box(
        Modifier.heightIn(min = 48.dp).clip(PillShape).background(if (!filled || !enabled) Color.Transparent else if (danger) Mts.Danger else Mts.BrandGreen)
            .border(1.dp, if (filled) Color.Transparent else Mts.Line, PillShape).alpha(if (enabled) 1f else 0.5f)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick).padding(horizontal = 20.dp),
        contentAlignment = Alignment.Center,
    ) { Text(stringResource(label), style = HqType.BodySmBold, color = if (!filled || !enabled) Mts.Ink else if (danger) Mts.Surface000 else Mts.OnGreen, maxLines = 1) }
}

/** The buttons under a bar or a step, at the right; one that does not fit beside the other goes under it, so no word is cut at large text. */
@Composable
private fun BarButtons(modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    FlowRow(modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(12.dp, Alignment.End), verticalArrangement = Arrangement.spacedBy(8.dp)) { content() }
}

@Composable
private fun BarFrame(content: @Composable androidx.compose.foundation.layout.ColumnScope.() -> Unit) {
    Column(
        Modifier.fillMaxWidth().clip(BarShape).background(Mts.Surface100).border(1.dp, Mts.Hairline, BarShape).navigationBarsPadding().imePadding().padding(horizontal = 16.dp, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp), content = content,
    )
}

@Composable
private fun BarHead(title: String, onCancel: () -> Unit) {
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Text(title, style = HqType.BodyBold, color = Mts.Ink, modifier = Modifier.weight(1f).semantics { liveRegion = LiveRegionMode.Polite })
        Box(Modifier.heightIn(min = 48.dp).clickable(role = Role.Button, onClick = onCancel).padding(horizontal = 8.dp), contentAlignment = Alignment.Center) {
            Text(stringResource(R.string.topic_fold_cancel), style = HqType.BodySmBold, color = Mts.BrandBlue)
        }
    }
}

/** The bar that takes the place of the box while messages are picked to fold (board T-Phone-Fold): how many, the topic, Fold. */
@Composable
fun FoldBar(pick: TopicPick, actions: TopicEditActions) {
    BackHandler(onBack = actions.onCancelPick)
    val count = pick.ids.size
    val ready = count > 0 && (pick.into != null || pick.name.isNotBlank()) && !pick.busy
    BarFrame {
        BarHead(if (count > 0) pluralStringResource(R.plurals.topic_fold_title, count, count) else stringResource(R.string.topic_fold_title_none), actions.onCancelPick)
        Text(stringResource(R.string.topic_fold_help), style = HqType.Caption, color = Mts.InkMuted)
        Row(Modifier.fillMaxWidth().heightIn(min = 48.dp), horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(stringResource(R.string.topic_fold_name_label), style = HqType.BodySm, color = Mts.Ink)
            if (pick.into != null) Text(pick.into.name, style = HqType.BodySmBold, color = Mts.Ink, textAlign = TextAlign.End, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
            else BasicTextField(
                value = pick.name, onValueChange = actions.onName, singleLine = true, textStyle = HqType.BodySmBold.copy(color = Mts.Ink, textAlign = TextAlign.End), cursorBrush = SolidColor(Mts.Ink),
                modifier = Modifier.weight(1f).heightIn(min = 48.dp).padding(vertical = 12.dp),
                decorationBox = { inner ->
                    Box(contentAlignment = Alignment.CenterEnd) {
                        if (pick.name.isEmpty()) Text(stringResource(R.string.topic_fold_name_placeholder), style = HqType.BodySm, color = Mts.InkMuted, textAlign = TextAlign.End, modifier = Modifier.fillMaxWidth())
                        inner()
                    }
                },
                keyboardOptions = HqKeyboard.Sentences,
            )
        }
        BarButtons {
            if (pick.into != null) BarButton(R.string.topic_fold_new, filled = false, onClick = actions.onClearInto)
            else BarButton(R.string.topic_fold_add_existing, filled = false) { actions.onChoose(ChoosePurpose.FoldInto) }
            BarButton(R.string.topic_fold_do, filled = true, enabled = ready, onClick = actions.onFold)
        }
    }
}

/** Moving messages out of a topic: to another topic, or out of every topic. Takes the place of the box on the topic's page while picking. */
@Composable
fun MoveBar(pick: TopicPick, actions: TopicEditActions) {
    BackHandler(onBack = actions.onCancelPick)
    val count = pick.ids.size
    BarFrame {
        BarHead(if (count > 0) pluralStringResource(R.plurals.topic_move_title, count, count) else stringResource(R.string.topic_move_title_none), actions.onCancelPick)
        Text(stringResource(R.string.topic_move_help), style = HqType.Caption, color = Mts.InkMuted)
        BarButtons {
            BarButton(R.string.topic_move_to_topic, filled = false, enabled = count > 0 && !pick.busy) { actions.onChoose(ChoosePurpose.MoveTo) }
            BarButton(R.string.topic_move_loose, filled = true, enabled = count > 0 && !pick.busy, onClick = actions.onMoveLoose)
        }
    }
}

/** [onClear] puts a cross in the field while something is typed. */
@Composable
internal fun TopicSearchField(value: String, placeholder: Int, onChange: (String) -> Unit, onClear: (() -> Unit)? = null) {
    BasicTextField(
        value = value, onValueChange = onChange, singleLine = true, textStyle = HqType.Body.copy(color = Mts.Ink), cursorBrush = SolidColor(Mts.Ink),
        modifier = Modifier.padding(start = 16.dp, end = 16.dp, bottom = 4.dp).fillMaxWidth().heightIn(min = 48.dp).clip(FieldShape).background(Mts.Surface000).border(1.dp, Mts.Line, FieldShape).padding(start = 16.dp),
        decorationBox = { inner ->
            Row(verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.weight(1f).padding(vertical = 11.dp).padding(end = if (onClear != null && value.isNotEmpty()) 0.dp else 16.dp)) { if (value.isEmpty()) Text(stringResource(placeholder), style = HqType.Body, color = Mts.InkMuted); inner() }
                if (onClear != null && value.isNotEmpty()) IconAction(HqIcons.Close, stringResource(R.string.search_clear), iconSize = 20.dp) { onClear() }
            }
        },
        keyboardOptions = HqKeyboard.Search,
        keyboardActions = HqKeyboard.searchActions(),
    )
}

/** The list of topics a fold, a move or a merge picks from: a search field, then the topics by recent activity. */
@Composable
fun TopicChooserSheet(choice: TopicChoice, title: String, actions: TopicEditActions) {
    SheetFrame(actions.onCloseChoice, top = ChooserTop) {
        Text(title, style = HqType.H2, color = Mts.Ink, modifier = Modifier.padding(start = 16.dp, end = 16.dp, bottom = 8.dp))
        TopicSearchField(choice.query, R.string.topic_pick_search, actions.onQuery)
        val hint = when {
            choice.failed -> R.string.topic_pick_failed
            choice.topics == null -> R.string.topic_pick_loading
            choice.topics.isEmpty() -> R.string.topic_pick_empty
            else -> null
        }
        if (hint != null) Text(stringResource(hint), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(16.dp))
        LazyColumn(Modifier.fillMaxWidth().weight(1f)) {
            items(choice.topics.orEmpty(), key = { it.ref.id }) { t ->
                val settled = if (t.state == TopicState.Settled) stringResource(R.string.topic_pick_settled) else null
                ActionRow(HqIcons.Topic, t.ref.name, listOfNotNull("#${t.ref.tag}", settled).joinToString(" · "), { actions.onChoice(t) })
            }
        }
    }
}

/** "Fix this topic" (board T-Phone-Fix): rename, merge, move messages out, keep open, remove. Each is undoable from the line at the bottom. */
@Composable
fun TopicFixSheet(fix: TopicFix, actions: TopicEditActions) {
    val back: () -> Unit = if (fix.step == FixStep.List) actions.onCloseFix else ({ actions.onFixStep(FixStep.List) })
    SheetFrame(back, top = null, scrolls = true) {
        // Each step is headed by what it does; the line about HQ filing things wrong belongs to the list of fixes only.
        val title = when (fix.step) { FixStep.List -> R.string.topic_fix_title; FixStep.Rename -> R.string.topic_fix_rename; FixStep.Remove -> R.string.topic_fix_remove }
        Text(stringResource(title), style = HqType.H2, color = Mts.Ink, modifier = Modifier.padding(start = 24.dp, end = 24.dp, bottom = if (fix.step == FixStep.List) 0.dp else 12.dp))
        if (fix.step == FixStep.List) Text(stringResource(R.string.topic_fix_note), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(start = 24.dp, end = 24.dp, top = 4.dp, bottom = 8.dp))
        when (fix.step) {
            FixStep.List -> {
                ActionRow(HqIcons.Edit, stringResource(R.string.topic_fix_rename), stringResource(R.string.topic_fix_rename_about), { actions.onFixStep(FixStep.Rename) })
                ActionRow(HqIcons.Topic, stringResource(R.string.topic_fix_merge), stringResource(R.string.topic_fix_merge_about), { actions.onChoose(ChoosePurpose.MergeInto) })
                ActionRow(HqIcons.Tasks, stringResource(R.string.topic_fix_move), stringResource(R.string.topic_fix_move_about), { actions.onMoveOut(fix.ref) })
                KeepOpenRow(fix, actions.onKeepOpen)
                ActionRow(HqIcons.Trash, stringResource(R.string.topic_fix_remove), stringResource(R.string.topic_fix_remove_about), { actions.onFixStep(FixStep.Remove) }, tint = Mts.Danger)
            }
            FixStep.Rename -> Column(Modifier.padding(horizontal = 24.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(stringResource(R.string.topic_fix_rename_label), style = HqType.Caption, color = Mts.InkMuted)
                BasicTextField(
                    value = fix.name, onValueChange = actions.onFixName, singleLine = true, textStyle = HqType.Body.copy(color = Mts.Ink), cursorBrush = SolidColor(Mts.Ink),
                    modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp).clip(FieldShape).background(Mts.Surface000).border(1.dp, Mts.Line, FieldShape).padding(horizontal = 16.dp, vertical = 11.dp),
                    keyboardOptions = HqKeyboard.Sentences,
                )
                Text(stringResource(R.string.topic_fix_rename_about), style = HqType.Caption, color = Mts.InkMuted)
                BarButtons(Modifier.padding(bottom = 16.dp)) {
                    BarButton(R.string.topic_fold_cancel, filled = false) { actions.onFixStep(FixStep.List) }
                    BarButton(R.string.topic_fix_save, filled = true, enabled = !fix.busy && fix.name.isNotBlank() && fix.name.trim() != fix.ref.name, onClick = actions.onRename)
                }
            }
            FixStep.Remove -> Column(Modifier.padding(horizontal = 24.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(stringResource(R.string.topic_fix_remove_ask, fix.ref.name), style = HqType.BodySm, color = Mts.Ink)
                BarButtons(Modifier.padding(bottom = 16.dp)) {
                    BarButton(R.string.topic_fix_remove_keep, filled = false) { actions.onFixStep(FixStep.List) }
                    BarButton(R.string.topic_fix_remove_do, filled = true, enabled = !fix.busy, danger = true, onClick = actions.onRemove)
                }
            }
        }
    }
}

@Composable
private fun KeepOpenRow(fix: TopicFix, onToggle: () -> Unit) {
    Row(
        Modifier.padding(horizontal = 8.dp).fillMaxWidth().heightIn(min = 64.dp).padding(horizontal = 16.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(16.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(HqIcons.Lock, null, Modifier.size(24.dp), tint = Mts.Ink)
        Column(Modifier.weight(1f)) {
            Text(stringResource(R.string.topic_fix_keep), style = HqType.BodyBold, color = Mts.Ink)
            Text(stringResource(R.string.topic_fix_keep_about), style = HqType.BodySm, color = Mts.InkMuted)
        }
        Switch(
            checked = fix.keptOpen, onCheckedChange = if (fix.busy) null else ({ _: Boolean -> onToggle() }),
            colors = SwitchDefaults.colors(
                checkedTrackColor = Mts.BrandGreen, checkedThumbColor = Mts.OnGreen, checkedBorderColor = Mts.BrandGreen,
                uncheckedTrackColor = Mts.Surface200, uncheckedThumbColor = Mts.Line, uncheckedBorderColor = Mts.Line,
            ),
        )
    }
}

/** What HQ proposes: the messages that read as one subject, and the name it would give them (board T-Phone-Suggest). */
@Composable
fun FoldSuggestionView(offer: FoldOffer, actions: TopicEditActions, modifier: Modifier = Modifier) {
    val shape = RoundedCornerShape(12.dp)
    val lead = stringResource(R.string.topic_suggest_lead)
    val ask = stringResource(R.string.topic_suggest_ask, offer.name, pluralStringResource(R.plurals.topic_messages, offer.messageIds.size, offer.messageIds.size))
    Column(
        modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp).clip(shape).border(1.dp, Mts.BrandBlue, shape).padding(12.dp)
            .semantics(mergeDescendants = false) { contentDescription = "$lead $ask" },
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(androidx.compose.ui.text.buildAnnotatedString {
            pushStyle(androidx.compose.ui.text.SpanStyle(fontWeight = androidx.compose.ui.text.font.FontWeight.Bold))
            append(lead)
            pop()
            append(" ")
            append(ask)
        }, style = HqType.BodySm, color = Mts.Ink)
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            BarButton(R.string.topic_suggest_fold, filled = true) { actions.onFoldOffer(offer) }
            BarButton(R.string.topic_suggest_not_now, filled = false) { actions.onDeclineOffer(offer) }
        }
    }
}

/** The warning before an edit that would also remove messages kept in topics: it takes the place of the box until the owner chooses. */
@Composable
fun EditDropBar(drop: EditDrop, actions: TopicEditActions) {
    BackHandler(onBack = actions.onDropKeep)
    val line = pluralStringResource(
        R.plurals.topic_edit_drop_line, drop.impact.messages, drop.impact.messages,
        TopicWords.names(drop.impact.topics.map { it.name }, stringResource(R.string.topic_and), stringResource(R.string.topic_edit_drop_topics)),
    )
    BarFrame {
        Row(Modifier.fillMaxWidth().semantics { liveRegion = LiveRegionMode.Assertive }, verticalAlignment = Alignment.Top, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Icon(HqIcons.Warning, null, Modifier.size(20.dp), tint = Mts.Amber)
            Text(line, style = HqType.BodySm, color = Mts.Ink, modifier = Modifier.weight(1f))
        }
        BarButtons {
            BarButton(R.string.topic_edit_drop_keep, filled = false, onClick = actions.onDropKeep)
            BarButton(R.string.topic_edit_drop_go, filled = true, danger = true, onClick = actions.onDropGo)
        }
    }
}
