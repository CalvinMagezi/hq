package example.hq.spike.ui.helpers

import example.hq.spike.ui.shell.AttentionKind
import example.hq.spike.ui.shell.AttentionOrInline
import example.hq.spike.ui.shell.SnackbarRow
import example.hq.spike.ui.shell.rememberAttentionKey
import androidx.compose.runtime.getValue
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.draw.drawBehind
import androidx.compose.animation.core.tween
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.LinearEasing
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import example.hq.spike.R
import example.hq.spike.ui.chat.Spinner
import example.hq.spike.ui.inbox.PrimaryButton
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.shell.pressClick
import example.hq.spike.ui.shell.pressFrame
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.asHeading
import example.hq.spike.ui.theme.Mts
import kotlinx.coroutines.delay

private val SmallText = HqType.Caption.copy(fontSize = 13.sp, lineHeight = 18.sp)
private const val LINE_MS = 4_000L

/** The Helpers place: filter chips, a card for each helper, finished ones folded into one row, and a button to start another. */
@Composable
fun HelpersScreen(shownUi: HelpersUi, actions: HelpersActions) {
    val ui = shownUi.copy(words = example.hq.spike.ui.shell.rememberWords())
    Box(Modifier.fillMaxSize()) {
        Column(Modifier.fillMaxSize()) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.weight(1f)) { Chips(ui, actions) }
                StopEverythingPill(Modifier.padding(end = 16.dp)) { actions.onStopEverythingAsk(true) }
            }
            Feed(ui, actions)
        }
        StartButton(Modifier.align(Alignment.BottomEnd).padding(16.dp), actions.onStartOpen)
        ui.line?.let { Snack(it, actions.onDismissLine, Modifier.align(Alignment.BottomCenter).padding(bottom = 4.dp)) }
    }
}

@Composable
private fun Chips(ui: HelpersUi, actions: HelpersActions) {
    Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp, vertical = 10.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        HelperFilter.entries.forEach { f ->
            val on = f == ui.filter
            val count = if (f == HelperFilter.All) null else ui.count(f)
            val label = stringResource(when (f) { HelperFilter.All -> R.string.helpers_filter_all; HelperFilter.Needs -> R.string.helpers_needs_your_ok; HelperFilter.Working -> R.string.helpers_filter_working; HelperFilter.Finished -> R.string.helpers_finished })
            Box(
                Modifier.heightIn(min = 48.dp).clip(CircleShape).selectable(selected = on, role = Role.Tab, onClick = { actions.onFilter(f) }),
                contentAlignment = Alignment.Center,
            ) {
                Box(
                    Modifier.heightIn(min = 36.dp).clip(CircleShape).then(if (on) Modifier.background(Mts.BrandGreen, CircleShape).border(1.dp, Mts.BrandGreen, CircleShape) else Modifier.border(1.dp, Mts.Line, CircleShape)).padding(horizontal = 14.dp),
                    contentAlignment = Alignment.Center,
                ) { Text(if (count != null) "$label $count" else label, style = HqType.BodySmBold, color = if (on) Mts.OnGreen else Mts.Ink, maxLines = 1) }
            }
        }
    }
}

/** Always there at the top of Helpers, whatever the filter and whether or not any helper runs: the one control that takes everything back. */
@Composable
private fun StopEverythingPill(modifier: Modifier, onClick: () -> Unit) {
    OutlineButton(stringResource(R.string.stop_everything_act), modifier.testTag("stop-everything"), color = Mts.DangerText, onClick = onClick)
}

@Composable
private fun Feed(ui: HelpersUi, actions: HelpersActions) {
    val shown = ui.cards.filter { matches(it, ui.filter) }
    val live = shown.filter { it.state != HelperState.Finished && it.state != HelperState.Stopped }
    val past = shown.filter { it.state == HelperState.Finished || it.state == HelperState.Stopped }
    val list = androidx.compose.foundation.lazy.rememberLazyListState()
    example.hq.spike.ui.shell.ReselectEffect(example.hq.spike.ui.shell.Place.Helpers, list)
    LazyColumn(Modifier.fillMaxSize(), state = list, contentPadding = PaddingValues(start = 16.dp, top = 4.dp, end = 16.dp, bottom = 104.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        if (ui.unanswered) item(key = "unanswered") { example.hq.spike.ui.shell.NotAnsweringLine(stringResource(R.string.helpers_offline_line), actions.onRefresh) }
        if (shown.isEmpty() && ui.loaded && !ui.unanswered) item { Text(emptyWords(ui.filter), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(vertical = 8.dp)) }
        val own = live.filter { it.own }
        val others = live.filter { !it.own }
        items(others, key = { it.id }) { HelperCardView(it, actions) }
        if (own.isNotEmpty()) {
            item(key = "own-title") { Text(stringResource(R.string.helpers_own_work).uppercase(), style = HqType.Group, color = Mts.InkMuted, modifier = Modifier.asHeading().padding(top = 8.dp)) }
            items(own, key = { it.id }) { HelperCardView(it, actions) }
        }
        if (past.isNotEmpty()) {
            val open = ui.finishedOpen || ui.filter == HelperFilter.Finished
            item(key = "finished") { FinishedRow(past, open) { actions.onToggleFinished() } }
            if (open) items(past, key = { "p-${it.id}" }) { PastRow(it) { actions.onOpen(it.id) } }
        }
    }
}

@Composable
private fun emptyWords(f: HelperFilter) = stringResource(when (f) {
    HelperFilter.All -> R.string.helpers_empty_all
    HelperFilter.Needs -> R.string.helpers_empty_needs
    HelperFilter.Working -> R.string.helpers_empty_working
    HelperFilter.Finished -> R.string.helpers_empty_finished
})

@Composable
private fun HelperCardView(c: HelperCard, actions: HelpersActions) {
    val shape = RoundedCornerShape(16.dp)
    val waiting = c.state == HelperState.NeedsOk
    Column(
        Modifier.fillMaxWidth().clip(shape).background(Mts.Surface100).border(1.dp, if (waiting) Mts.Amber else Mts.Hairline, shape)
            .then(if (c.own) Modifier.drawBehind { drawRect(Mts.BrandIndigo, size = Size(OWN_RULE.toPx(), size.height)) } else Modifier)
            .clickable(role = Role.Button, onClickLabel = stringResource(R.string.inbox_open_helper)) { actions.onOpen(c.id) }.padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.Top) {
            Text(c.title, style = HqType.BodyBold.copy(fontSize = 17.sp), color = Mts.Ink, maxLines = 2, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
            StatePill(c.state, c.own)
        }
        Text(listOf(stringResource(R.string.helpers_agent_where, c.agent, c.where), c.time).filter { it.isNotBlank() }.joinToString(" · "), style = HqType.BodySm, color = Mts.InkMuted)
        c.unsandboxed?.let { Text(HelperWords.unsandboxedBadge(example.hq.spike.ui.shell.rememberWords(), it), style = HqType.NavLabel, color = Mts.DangerText) }
        Text(c.line, style = HqType.BodySm, color = Mts.Ink)
        c.job?.let { Text(HelperWords.jobLine(example.hq.spike.ui.shell.rememberWords(), it), style = HqType.BodySm, color = Mts.InkMuted) }
        if (c.state == HelperState.Working) WorkingBar()
        if (waiting && c.ask != null && HelperWords.canAnswerInline(c.ask)) {
            if (c.ask.kind == AskKind.Command) Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp)).background(Mts.Surface000).padding(horizontal = 10.dp, vertical = 8.dp)) {
                c.ask.detail.forEach { Text(it, style = HqType.Caption.copy(fontFamily = androidx.compose.ui.text.font.FontFamily.Monospace, fontSize = 12.sp, lineHeight = 17.sp), color = Mts.Ink) }
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                PrimaryButton(stringResource(R.string.notice_action_allow_once), Modifier.weight(1f)) { actions.onAllow(c.sessionId, c.ask) }
                OutlineButton(stringResource(R.string.confirm_not_now), Modifier.weight(1f)) { actions.onNotNow(c.sessionId, c.ask) }
            }
            Text(HelperWords.allowHint(example.hq.spike.ui.shell.rememberWords(), c.ask), style = SmallText, color = Mts.InkMuted)
        } else if (waiting) {
            // What it asks is too long to read here, or cannot be read at all: the owner reads all of it on the helper's own page.
            PrimaryButton(stringResource(R.string.inbox_open_helper), Modifier.fillMaxWidth()) { actions.onOpen(c.id) }
        }
    }
}

/** A helper that is working: a 4 dp track with a Blue stretch moving along it. HQ has no percent to give, so none is drawn. */
@Composable
private fun WorkingBar() {
    val sweep by rememberInfiniteTransition(label = "working").animateFloat(0f, 1f, infiniteRepeatable(tween(SWEEP_MS, easing = LinearEasing)), label = "sweep")
    Box(
        Modifier.fillMaxWidth().height(4.dp).clip(RoundedCornerShape(2.dp)).background(Mts.Surface200).drawBehind {
            val stretch = size.width * SWEEP_SHARE
            val from = ((size.width + stretch) * sweep - stretch).coerceAtLeast(0f)
            val to = ((size.width + stretch) * sweep).coerceAtMost(size.width)
            if (to > from) drawRect(Mts.BrandBlue, Offset(from, 0f), Size(to - from, size.height))
        },
    )
}

private val OWN_RULE = 3.dp
private const val SWEEP_MS = 1_600
private const val SWEEP_SHARE = 0.4f

@Composable
internal fun OutlineButton(label: String, modifier: Modifier = Modifier, enabled: Boolean = true, color: Color = Mts.Ink, maxLines: Int = 1, onClick: () -> Unit) {
    val press = example.hq.spike.ui.shell.rememberPress()
    Box(
        modifier.heightIn(min = 48.dp).pressFrame(press, enabled).clip(CircleShape).border(1.dp, Mts.Line, CircleShape).pressClick(press, enabled, onClick = onClick).padding(horizontal = 24.dp),
        contentAlignment = Alignment.Center,
    ) { Text(label, style = HqType.BodySmBold, color = color, maxLines = maxLines) }
}

@Composable
internal fun StatePill(state: HelperState, own: Boolean = false) {
    val (color, spin) = when (state) {
        HelperState.NeedsOk -> Mts.Amber to false
        HelperState.Working -> Mts.BrandBlue to true
        HelperState.Offline, HelperState.Lost -> Mts.Amber to false
        else -> Mts.InkMuted to false
    }
    Row(
        Modifier.heightIn(min = 28.dp).clip(CircleShape).border(1.dp, if (color == Mts.InkMuted) Mts.Line else color, CircleShape).padding(horizontal = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        if (spin) Spinner(14, color)
        Text(HelperWords.stateWords(example.hq.spike.ui.shell.rememberWords(), state, own), style = HqType.NavLabel, color = color)
    }
}

@Composable
private fun FinishedRow(past: List<HelperCard>, open: Boolean, onToggle: () -> Unit) {
    val shape = RoundedCornerShape(12.dp)
    Row(
        Modifier.fillMaxWidth().heightIn(min = 56.dp).clip(shape).background(Mts.Surface100).clickable(role = Role.Button, onClickLabel = stringResource(if (open) R.string.helpers_hide_finished else R.string.helpers_show_finished), onClick = onToggle).padding(horizontal = 16.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(16.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(stringResource(R.string.helpers_finished), style = HqType.BodyBold, color = Mts.Ink)
            Text(listOf(past.first().title, past.first().time).filter { it.isNotBlank() }.joinToString(" · "), style = HqType.BodySm, color = Mts.InkMuted)
        }
        Text("${past.size}", style = HqType.BodySm, color = Mts.InkMuted)
        Icon(if (open) HqIcons.ChevronUp else HqIcons.ChevronRight, null, Modifier.size(20.dp), tint = Mts.InkMuted)
    }
}

@Composable
private fun PastRow(c: HelperCard, onClick: () -> Unit) {
    val shape = RoundedCornerShape(12.dp)
    Column(Modifier.fillMaxWidth().clip(shape).border(1.dp, Mts.Hairline, shape).clickable(role = Role.Button, onClick = onClick).padding(horizontal = 16.dp, vertical = 10.dp)) {
        Text(c.title, style = HqType.BodyBold, color = Mts.Ink, maxLines = 2, overflow = TextOverflow.Ellipsis)
        Text(listOf(HelperWords.stateWords(example.hq.spike.ui.shell.rememberWords(), c.state, c.own), c.agent, c.time).filter { it.isNotBlank() }.joinToString(" · "), style = HqType.BodySm, color = Mts.InkMuted)
        if (c.generic && c.folder.isNotBlank()) Text(c.folder, style = SmallText, color = Mts.InkMuted)
    }
}

@Composable
private fun StartButton(modifier: Modifier, onClick: () -> Unit) {
    Row(
        modifier.heightIn(min = 56.dp).clip(CircleShape).background(Mts.BrandGreen).clickable(role = Role.Button, onClick = onClick).padding(start = 20.dp, end = 24.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically,
    ) { Icon(HqIcons.Plus, null, Modifier.size(24.dp), tint = Mts.OnGreen); Text(stringResource(R.string.helpers_start_a_helper), style = HqType.BodySmBold, color = Mts.OnGreen) }
}

@Composable
internal fun Snack(line: HelperLine, onDismiss: () -> Unit, modifier: Modifier) {
    AttentionOrInline(AttentionKind.Snackbar, rememberAttentionKey(), modifier, onDismiss, restartOn = line) { m -> SnackbarRow(line.text, null, {}, m) }
}
