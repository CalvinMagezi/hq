package example.hq.spike.ui.tasks

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.input.OffsetMapping
import androidx.compose.ui.text.input.TransformedText
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import example.hq.spike.R
import example.hq.spike.data.HqClient
import example.hq.spike.data.HqClient.TaskItem
import example.hq.spike.ui.chat.ActionRow
import example.hq.spike.ui.chat.SheetFrame
import example.hq.spike.ui.chat.blocks.IconAction
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.shell.Words
import example.hq.spike.ui.shell.consumeTouches
import example.hq.spike.ui.shell.rememberWords
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import example.hq.spike.ui.theme.asHeading
import example.hq.spike.ui.theme.rememberFieldText
import java.time.LocalDate
import example.hq.spike.ui.theme.HqKeyboard

private val Highlight = Mts.BrandBlue.copy(alpha = 0x40 / 255f)
private val SmallText = HqType.Caption.copy(fontSize = 13.sp, lineHeight = 18.sp)
private fun priorities(w: Words) = listOf<Pair<String?, String>>(
    null to w.s(R.string.tasks_priority_none), "low" to w.s(R.string.tasks_priority_low), "normal" to w.s(R.string.tasks_priority_normal),
    "high" to w.s(R.string.tasks_priority_high), "urgent" to w.s(R.string.tasks_priority_urgent),
)

/** Paints the words HQ understood on a wash, without changing the text. */
private class Understood(private val w: Words, private val today: LocalDate) : VisualTransformation {
    override fun filter(text: AnnotatedString): TransformedText {
        val spans = QuickAdd.parse(w, text.text, today).understood
        val styled = buildAnnotatedString {
            append(text.text)
            spans.forEach { addStyle(SpanStyle(background = Highlight), it.range.first, it.range.last + 1) }
        }
        return TransformedText(styled, OffsetMapping.Identity)
    }
}

/** The one green button of a sheet, grey while there is nothing to send. */
@Composable
private fun MainButton(label: String, enabled: Boolean, onClick: () -> Unit) {
    Box(
        Modifier.fillMaxWidth().heightIn(min = 48.dp).clip(CircleShape).background(if (enabled) Mts.BrandGreen else Mts.Surface200).clickable(enabled = enabled, role = Role.Button, onClick = onClick).padding(horizontal = 16.dp),
        contentAlignment = Alignment.Center,
    ) { Text(label, style = HqType.BodySmBold, color = if (enabled) Mts.OnGreen else Mts.InkMuted) }
}

/** A new task in one line: the words HQ understood become chips, and Add task saves at once. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun QuickAddSheet(q: QuickState, today: LocalDate, actions: TasksActions) {
    val w = rememberWords()
    val parsed = QuickAdd.parse(w, q.text, today)
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    val close = { actions.onQuick(null) }
    SheetFrame(close, top = if (q.more) 96.dp else 200.dp) {
        Column(Modifier.verticalScroll(rememberScrollState()).padding(start = 16.dp, end = 16.dp, bottom = 16.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(stringResource(R.string.tasks_new_task), style = HqType.H2, color = Mts.Ink, modifier = Modifier.weight(1f))
                IconAction(HqIcons.Close, w.s(R.string.close), iconSize = 24.dp, onClick = close)
            }
            val shape = RoundedCornerShape(12.dp)
            val field = rememberFieldText(q.text) { actions.onQuick(q.copy(text = it)) }
            BasicTextField(
                value = field.value, onValueChange = field.onChange, textStyle = HqType.Body.copy(color = Mts.Ink), cursorBrush = SolidColor(Mts.Ink),
                visualTransformation = remember(today) { Understood(w, today) },
                modifier = Modifier.fillMaxWidth().heightIn(min = 80.dp).clip(shape).background(Mts.Surface000).border(2.dp, Mts.BrandBlue, shape).padding(horizontal = 16.dp, vertical = 12.dp).focusRequester(focus),
                decorationBox = { inner -> Box { if (q.text.isEmpty()) Text(stringResource(R.string.tasks_what_needs_doing), style = HqType.Body, color = Mts.InkMuted); inner() } },
                keyboardOptions = HqKeyboard.Sentences,
            )
            if (parsed.understood.isNotEmpty()) {
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    parsed.understood.forEach { u ->
                        Row(
                            Modifier.heightIn(min = 48.dp).clip(CircleShape).background(Mts.Surface200).clickable(role = Role.Button, onClickLabel = w.s(R.string.tasks_remove_chip, u.label)) { actions.onQuick(q.copy(text = without(q.text, u.range))) }.padding(start = 14.dp, end = 8.dp),
                            horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically,
                        ) { Text(u.label, style = HqType.BodySmBold, color = Mts.Ink); Icon(HqIcons.Close, null, Modifier.size(18.dp), tint = Mts.Ink) }
                    }
                }
                Text(stringResource(R.string.tasks_words_hq_understood_are), style = SmallText, color = Mts.InkMuted)
            }
            if (q.more) MoreFields(q, today, actions) else QuickPills(q, actions)
            q.error?.let { Text(it, style = HqType.BodySm, color = Mts.Amber) }
            val label = w.s(if (q.saving) R.string.tasks_adding else if (q.more) R.string.quick_note_save else R.string.tasks_add_task)
            MainButton(label, enabled = parsed.title.isNotBlank() && !q.saving, onClick = actions.onQuickSave)
        }
    }
}

/** One pick from a short list: a heading, a row for each choice, and a tick on the one that is set. */
@Composable
internal fun <T> ChoiceSheet(title: String, choices: List<Pair<T, String>>, current: T?, onClose: () -> Unit, onPick: (T) -> Unit) {
    SheetFrame(onClose, top = null) {
        Text(title, style = HqType.H2, color = Mts.Ink, modifier = Modifier.asHeading().padding(start = 16.dp, end = 16.dp, bottom = 8.dp))
        choices.forEach { (key, label) ->
            val on = current != null && key == current
            Row(
                Modifier.fillMaxWidth().heightIn(min = 52.dp).selectable(selected = on, role = Role.RadioButton, onClick = { onPick(key) }).padding(horizontal = 16.dp, vertical = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(label, style = HqType.BodyBold, color = Mts.Ink, modifier = Modifier.weight(1f))
                if (on) Icon(HqIcons.Check, null, Modifier.size(24.dp), tint = Mts.BrandGreen)
            }
        }
    }
}

/** Takes one understood word out of the text and tidies the gap. */
internal fun without(text: String, range: IntRange): String =
    (text.substring(0, range.first) + text.substring(range.last + 1)).replace(Regex("\\s{2,}"), " ").trim()

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun QuickPills(q: QuickState, actions: TasksActions) {
    val w = rememberWords()
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Pill(w.s(R.string.tasks_today), false) { actions.onQuick(q.copy(text = (q.text.trim() + " today").trim())) }
        Pill(w.s(R.string.tasks_next_week), false) { actions.onQuick(q.copy(text = (q.text.trim() + " next week").trim())) }
        Pill(w.s(R.string.tasks_add_details), false) { actions.onQuick(q.copy(more = true)) }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun MoreFields(q: QuickState, today: LocalDate, actions: TasksActions) {
    val w = rememberWords()
    val shape = RoundedCornerShape(12.dp)
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Column(Modifier.fillMaxWidth().clip(shape).border(1.dp, Mts.Line, shape).background(Mts.Surface100).padding(horizontal = 16.dp, vertical = 8.dp)) {
            Text(stringResource(R.string.tasks_notes_optional), style = HqType.Caption.copy(fontWeight = androidx.compose.ui.text.font.FontWeight.Bold), color = Mts.InkMuted)
            BasicTextField(q.notes, { actions.onQuick(q.copy(notes = it)) }, Modifier.fillMaxWidth().heightIn(min = 48.dp), textStyle = HqType.Body.copy(color = Mts.Ink), cursorBrush = SolidColor(Mts.Ink), keyboardOptions = HqKeyboard.Sentences)
        }
        Text(stringResource(R.string.tasks_priority), style = HqType.Caption.copy(fontWeight = androidx.compose.ui.text.font.FontWeight.Bold), color = Mts.InkMuted)
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            priorities(w).forEach { (key, label) -> Pill(label, q.priority == key) { actions.onQuick(q.copy(priority = key)) } }
        }
        Text(stringResource(R.string.tasks_due), style = HqType.Caption.copy(fontWeight = androidx.compose.ui.text.font.FontWeight.Bold), color = Mts.InkMuted)
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Pill(w.s(R.string.tasks_priority_none), q.due == null) { actions.onQuick(q.copy(due = null)) }
            Pill(w.s(R.string.tasks_today), q.due == today) { actions.onQuick(q.copy(due = today)) }
            Pill(w.s(R.string.tasks_tomorrow), q.due == today.plusDays(1)) { actions.onQuick(q.copy(due = today.plusDays(1))) }
            Pill(w.s(R.string.tasks_next_week), q.due == TasksLogic.nextMonday(today)) { actions.onQuick(q.copy(due = TasksLogic.nextMonday(today))) }
        }
        Text(stringResource(R.string.tasks_it_goes_to_your), style = SmallText, color = Mts.InkMuted)
    }
}

@Composable
private fun Pill(label: String, selected: Boolean, onClick: () -> Unit) {
    Box(
        Modifier.heightIn(min = 48.dp).widthIn(min = 48.dp).clip(CircleShape).then(if (selected) Modifier.background(Mts.Surface200).border(1.dp, Mts.BrandGreen, CircleShape) else Modifier.border(1.dp, Mts.Line, CircleShape))
            .selectable(selected = selected, role = Role.Button, onClick = onClick).padding(horizontal = 10.dp),
        contentAlignment = Alignment.Center,
    ) { Text(label, style = HqType.BodySmBold, color = Mts.Ink, maxLines = 1) }
}

/** A task on its own page. A task that HQ finished leads with a card to mark it done or send it back. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun TaskPage(d: TaskDetail, today: LocalDate, actions: TasksActions) {
    BackHandler { actions.onClose() }
    val w = rememberWords()
    val t = d.task
    val menu = remember { androidx.compose.runtime.mutableStateOf(false) }
    val more = remember { androidx.compose.runtime.mutableStateOf(false) }
    Column(Modifier.fillMaxSize().background(Mts.Surface000).consumeTouches().statusBarsPadding().navigationBarsPadding()) {
        Row(Modifier.fillMaxWidth().heightIn(min = 64.dp).padding(start = 4.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            IconAction(HqIcons.ArrowBack, w.s(R.string.notify_back), iconSize = 24.dp, onClick = actions.onClose)
            Text(stringResource(R.string.tasks_task), style = HqType.BodyBold, color = Mts.Ink, modifier = Modifier.weight(1f).padding(start = 4.dp))
            if (t.archivedAt == null) IconAction(HqIcons.MoreVertical, w.s(R.string.tasks_more), iconSize = 24.dp) { menu.value = true }
        }
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(start = 16.dp, top = 8.dp, end = 16.dp, bottom = 24.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            Text(t.title, style = HqType.H2, color = Mts.Ink)
            if (t.archivedAt != null) { ArchivedCard(t, actions); if (t.description.isNotBlank()) Text(t.description, style = HqType.Body, color = Mts.Ink); return@Column }
            if (t.status == "ready_for_review") ReadyCard(t, actions) else StatusRow(t, actions)
            val ready = t.status == "ready_for_review"
            if (t.description.isNotBlank()) {
                if (ready) Label(w.s(R.string.tasks_what_was_done))
                Text(remember(t.description) { TaskLinks.annotated(t.description) }, style = HqType.Body, color = Mts.Ink)
            }
            d.checkpoint?.let { Checkpoint(it) }
            d.error?.let { Text(it, style = HqType.BodySm, color = Mts.Amber) }
            if (ready) MoreAbout(open = more.value, onToggle = { more.value = !more.value }) { Details(d, today, actions) } else Details(d, today, actions)
        }
    }
    if (menu.value) SheetFrame({ menu.value = false }, top = null) { ActionRow(HqIcons.Trash, w.s(R.string.tasks_delete_action), w.s(R.string.tasks_delete_hint), { menu.value = false; actions.onArchive() }) }
    when (d.prompt) {
        "status" -> ChoiceSheet(w.s(R.string.tasks_set_status), listOf("to_do", "in_progress", "blocked", "ready_for_review", "complete").map { it to TasksLogic.statusWords(w, it) }, t.status, { actions.onPrompt(null) }) { actions.onStatus(it) }
        "priority" -> ChoiceSheet(w.s(R.string.tasks_set_priority), priorities(w).map { (key, label) -> key.orEmpty() to label }, t.priority.orEmpty(), { actions.onPrompt(null) }) { actions.onPriority(it.ifEmpty { null }) }
    }
    if (d.prompt == "sendback") SendBackDialog(d, actions)
}

/** Where the last helper on this task left off, so a review starts from what it said it did. */
@Composable
private fun Checkpoint(c: HqClient.TaskCheckpoint) {
    val w = rememberWords()
    val parts = listOf(R.string.task_cp_so_far to c.summary, R.string.task_cp_next to c.nextStep, R.string.task_cp_questions to c.openQuestions).filter { it.second.isNotBlank() }
    if (parts.isEmpty()) return
    Label(w.s(R.string.task_cp_title))
    parts.forEach { (label, text) ->
        Column {
            Text(w.s(label), style = HqType.BodySmBold, color = Mts.Ink)
            Text(text, style = HqType.BodySm, color = Mts.InkMuted)
        }
    }
}

/** An archived task is read only: it says so, keeps its comments and links, and offers to bring it back. */
@Composable
private fun ArchivedCard(t: TaskItem, actions: TasksActions) {
    val w = rememberWords()
    val shape = RoundedCornerShape(12.dp)
    Column(Modifier.fillMaxWidth().clip(shape).background(Mts.Surface100).border(1.dp, Mts.Hairline, shape).padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Text(w.s(R.string.tasks_archived_notice, TasksLogic.readyAgo(w, t.archivedAt, java.time.LocalDateTime.now(java.time.ZoneOffset.UTC)) ?: w.s(R.string.tasks_earlier)), style = HqType.BodySm, color = Mts.Ink)
        Box(Modifier.heightIn(min = 48.dp).clip(CircleShape).background(Mts.BrandGreen).clickable(role = Role.Button, onClick = actions.onRestore).padding(horizontal = 24.dp), contentAlignment = Alignment.Center) { Text(stringResource(R.string.tasks_restore), style = HqType.BodySmBold, color = Mts.OnGreen) }
    }
}

@Composable
private fun Details(d: TaskDetail, today: LocalDate, actions: TasksActions) {
    Facts(d.task, today)
    SubTasks(d, actions)
    Comments(d, actions)
}

/** A task waiting for a check keeps its detail folded away, so the card and what was done lead. */
@Composable
private fun MoreAbout(open: Boolean, onToggle: () -> Unit, content: @Composable () -> Unit) {
    val w = rememberWords()
    val shape = RoundedCornerShape(12.dp)
    Row(
        Modifier.fillMaxWidth().heightIn(min = 56.dp).clip(shape).background(Mts.Surface100).clickable(role = Role.Button, onClickLabel = w.s(if (open) R.string.tasks_hide_details else R.string.tasks_show_details), onClick = onToggle).padding(horizontal = 16.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(stringResource(R.string.tasks_more_about_this_task), style = HqType.BodyBold, color = Mts.Ink)
            Text(stringResource(R.string.tasks_priority_dates_sub_tasks), style = HqType.BodySm, color = Mts.InkMuted)
        }
        Icon(if (open) HqIcons.ChevronUp else HqIcons.ChevronDown, null, Modifier.size(20.dp), tint = Mts.InkMuted)
    }
    if (open) content()
}

@Composable
private fun Label(text: String) = Text(text.uppercase(), style = HqType.Group.copy(letterSpacing = 0.06.em), color = Mts.InkMuted)

@Composable
private fun ReadyCard(t: TaskItem, actions: TasksActions) {
    val w = rememberWords()
    val shape = RoundedCornerShape(12.dp)
    Column(Modifier.fillMaxWidth().clip(shape).background(Mts.Surface100).border(1.dp, Mts.Amber, shape).padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Text(stringResource(R.string.tasks_ready_for_you_to), style = HqType.BodyBold, color = Mts.Amber)
        Text(TasksLogic.readyAgo(w, t.readyAt, java.time.LocalDateTime.now(java.time.ZoneOffset.UTC))?.let { w.s(R.string.tasks_finished_ago, it) } ?: w.s(R.string.tasks_finished_plain), style = HqType.BodySm, color = Mts.Ink)
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Box(Modifier.weight(1f).heightIn(min = 48.dp).clip(CircleShape).background(Mts.BrandGreen).clickable(role = Role.Button, onClick = actions.onMarkDone), contentAlignment = Alignment.Center) { Text(stringResource(R.string.tasks_mark_done), style = HqType.BodySmBold, color = Mts.OnGreen) }
            Box(Modifier.weight(1f).heightIn(min = 48.dp).clip(CircleShape).border(1.dp, Mts.Line, CircleShape).clickable(role = Role.Button) { actions.onPrompt("sendback") }, contentAlignment = Alignment.Center) { Text(stringResource(R.string.tasks_send_back), style = HqType.BodySmBold, color = Mts.Ink) }
        }
    }
}

@Composable
private fun StatusRow(t: TaskItem, actions: TasksActions) {
    val w = rememberWords()
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(
            Modifier.weight(1f).heightIn(min = 48.dp).clip(CircleShape).background(Mts.Surface200).clickable(role = Role.Button, onClickLabel = w.s(R.string.tasks_change_status)) { actions.onPrompt("status") }.padding(horizontal = 16.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(Modifier.size(10.dp).background(Mts.BrandBlue, CircleShape))
            Text(TasksLogic.statusWords(w, t.status), style = HqType.BodySmBold, color = Mts.Ink, modifier = Modifier.weight(1f))
            Icon(HqIcons.ChevronDown, null, Modifier.size(20.dp), tint = Mts.Ink)
        }
        Row(
            Modifier.heightIn(min = 48.dp).clip(CircleShape).border(1.dp, Mts.Line, CircleShape).clickable(role = Role.Button, onClickLabel = w.s(R.string.tasks_change_priority)) { actions.onPrompt("priority") }.padding(horizontal = 16.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(TasksLogic.priorityWords(w, t.priority) ?: w.s(R.string.tasks_priority), style = HqType.BodySmBold, color = if (t.priority == "high" || t.priority == "urgent") Mts.Amber else Mts.Ink)
            Icon(HqIcons.ChevronDown, null, Modifier.size(20.dp), tint = Mts.Ink)
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Facts(t: TaskItem, today: LocalDate) {
    val w = rememberWords()
    val facts = listOfNotNull(t.assignees.firstOrNull()?.let { if (it.equals("hq", ignoreCase = true)) w.s(R.string.tasks_for_hq) else w.s(R.string.tasks_for_who, it) }, t.tags.firstOrNull(), TasksLogic.parse(t.startDate)?.let { w.s(R.string.tasks_starts_date, TasksLogic.day(it, today)) }, TasksLogic.parse(t.dueDate)?.let { w.s(R.string.tasks_due_date, TasksLogic.day(it, today)) })
    if (facts.isEmpty()) return
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        facts.forEach { Box(Modifier.heightIn(min = 32.dp).clip(CircleShape).border(1.dp, Mts.Hairline, CircleShape).padding(horizontal = 12.dp), contentAlignment = Alignment.Center) { Text(it, style = HqType.Caption.copy(fontSize = 13.sp), color = Mts.InkMuted) } }
    }
}

@Composable
internal fun SubTasks(d: TaskDetail, actions: TasksActions) {
    val w = rememberWords()
    val subs = d.subtasks
    if (subs.isEmpty() && d.prompt != "sub" && d.task.parentId != null) return
    Row(Modifier.fillMaxWidth().semantics(mergeDescendants = true) {}, horizontalArrangement = Arrangement.SpaceBetween) {
        Label(w.s(R.string.tasks_sub_tasks))
        if (d.subsKnown) Text(TasksLogic.subtaskLabel(w, subs.count { it.status == "complete" }, subs.size), style = HqType.BodySm, color = Mts.InkMuted)
    }
    if (subs.isNotEmpty()) {
        val done = subs.count { it.status == "complete" }.toFloat() / subs.size
        Box(Modifier.fillMaxWidth().size(width = 0.dp, height = 4.dp).background(Mts.Surface200, RoundedCornerShape(2.dp))) { Box(Modifier.fillMaxWidth(done).size(width = 0.dp, height = 4.dp).background(Mts.BrandBlue, RoundedCornerShape(2.dp))) }
    }
    subs.forEach { s ->
        val on = s.status == "complete"
        Row(Modifier.fillMaxWidth().heightIn(min = 48.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(48.dp).clickable(role = Role.Checkbox, onClickLabel = w.s(if (on) R.string.tasks_mark_not_done else R.string.tasks_mark_done)) { actions.onToggleSub(s) }, contentAlignment = Alignment.Center) {
                Box(Modifier.size(22.dp).then(if (on) Modifier.background(Mts.BrandGreen, RoundedCornerShape(6.dp)) else Modifier.border(2.dp, Mts.Line, RoundedCornerShape(6.dp))), contentAlignment = Alignment.Center) { if (on) Icon(HqIcons.CheckSmall, null, Modifier.size(16.dp), tint = Mts.OnGreen) }
            }
            Text(s.title, style = HqType.Body, color = if (on) Mts.InkMuted else Mts.Ink, textDecoration = if (on) androidx.compose.ui.text.style.TextDecoration.LineThrough else null)
        }
    }
    if (d.prompt == "sub") Entry(w.s(R.string.tasks_add_a_sub_task), d.draft, !d.busy, actions.onDraft, actions.onAddSub)
    else Row(Modifier.heightIn(min = 48.dp).clickable(role = Role.Button) { actions.onPrompt("sub") }, horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
        Icon(HqIcons.Plus, null, Modifier.size(20.dp), tint = Mts.BrandBlue); Text(stringResource(R.string.tasks_add_a_sub_task), style = HqType.BodySmBold, color = Mts.BrandBlue)
    }
}

@Composable
private fun Comments(d: TaskDetail, actions: TasksActions) {
    val w = rememberWords()
    if (d.comments.isNotEmpty()) Label(w.s(R.string.tasks_comments))
    d.comments.forEach { c ->
        Column { Text(c.author.ifBlank { w.s(R.string.tasks_someone) }, style = HqType.BodySmBold, color = Mts.Ink); Text(c.body, style = HqType.BodySm, color = Mts.InkMuted) }
    }
    if (d.prompt == null) Entry(w.s(R.string.tasks_add_a_comment), d.draft, !d.busy, actions.onDraft, actions.onComment)
}

@Composable
private fun Entry(hint: String, value: String, enabled: Boolean, onChange: (String) -> Unit, onSend: () -> Unit) {
    val w = rememberWords()
    val shape = RoundedCornerShape(24.dp)
    val canSend = enabled && value.isNotBlank()
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        BasicTextField(
            value, onChange, Modifier.weight(1f).heightIn(min = 48.dp).clip(shape).background(Mts.Surface100).border(1.dp, Mts.Line, shape).padding(horizontal = 16.dp, vertical = 11.dp),
            textStyle = HqType.Body.copy(color = Mts.Ink), cursorBrush = SolidColor(Mts.Ink),
            decorationBox = { inner -> Box { if (value.isEmpty()) Text(hint, style = HqType.Body, color = Mts.InkMuted); inner() } },
            keyboardOptions = HqKeyboard.Sentences,
        )
        Box(Modifier.size(48.dp).clip(CircleShape).background(if (canSend) Mts.BrandGreen else Mts.Surface200).alpha(if (canSend) 1f else 0.5f).clickable(enabled = canSend, role = Role.Button, onClickLabel = w.s(R.string.chat_send), onClick = onSend), contentAlignment = Alignment.Center) {
            Icon(HqIcons.Send, null, Modifier.size(24.dp), tint = if (canSend) Mts.OnGreen else Mts.InkMuted)
        }
    }
}

@Composable
private fun SendBackDialog(d: TaskDetail, actions: TasksActions) {
    BackHandler { actions.onPrompt(null) }
    Box(Modifier.fillMaxSize()) {
        Box(Modifier.fillMaxSize().background(Color.Black.copy(alpha = 0.62f)).clickable(onClick = { actions.onPrompt(null) }))
        Column(Modifier.padding(start = 24.dp, top = 160.dp, end = 24.dp).fillMaxWidth().clip(RoundedCornerShape(28.dp)).background(Mts.Surface200).padding(24.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text(stringResource(R.string.tasks_what_should_change), style = HqType.H2, color = Mts.Ink)
            Text(stringResource(R.string.tasks_your_answer_goes_on), style = HqType.BodySm, color = Mts.InkMuted)
            val shape = RoundedCornerShape(12.dp)
            BasicTextField(d.draft, actions.onDraft, Modifier.fillMaxWidth().heightIn(min = 96.dp).clip(shape).background(Mts.Surface000).border(1.dp, Mts.Line, shape).padding(12.dp), textStyle = HqType.Body.copy(color = Mts.Ink), cursorBrush = SolidColor(Mts.Ink), keyboardOptions = HqKeyboard.Sentences)
            MainButton(stringResource(R.string.tasks_send_back), enabled = d.draft.isNotBlank() && !d.busy, onClick = actions.onSendBack)
        }
    }
}
