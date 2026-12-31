package example.hq.spike.ui.chat

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.WatchedSession
import example.hq.spike.data.WorkItem
import example.hq.spike.ui.helpers.HelperWords
import example.hq.spike.ui.helpers.LaneTone
import example.hq.spike.ui.helpers.Lanes
import example.hq.spike.ui.helpers.OutlineButton
import example.hq.spike.ui.helpers.laneHead
import example.hq.spike.ui.shell.LocalGoTo
import example.hq.spike.ui.shell.Place
import example.hq.spike.ui.shell.SheetBackHandler
import example.hq.spike.ui.shell.SheetScrim
import example.hq.spike.ui.shell.Words
import example.hq.spike.ui.shell.rememberSheetDrag
import example.hq.spike.ui.shell.rememberWords
import example.hq.spike.ui.shell.sheetDrag
import example.hq.spike.ui.shell.sheetTop
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

private val SheetShape = RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp)
private val SheetTop = 152.dp
private val CircleSize = 56.dp
private val RingWidth = 4.dp
private val ItemWidth = 72.dp

/** The helpers in the Work list, one circle each. */
val LocalWorkHelpers = compositionLocalOf<List<WorkItem>> { emptyList() }

/**
 * The helpers that run now, one circle each, over the chat: initials inside, what is left of the agent's allowance as the ring round it.
 * It draws nothing while no helper runs, so it comes and goes with the helpers. It scrolls when there are more than fit.
 */
@Composable
fun HelperStoryRow(sessions: SessionsUi, onOpen: (String) -> Unit, modifier: Modifier = Modifier, onOpenTeam: (String) -> Unit = {}) {
    val w = rememberWords()
    val work = LocalWorkHelpers.current
    val go = LocalGoTo.current
    val here = HelperWords.placeName(w, "")
    val stories = HelperStories.stories(sessions, work, stringResource(R.string.sessions_unnamed), here)
    val teams = sessions.workingTeams
    if (stories.isEmpty() && teams.isEmpty()) return
    LazyRow(modifier.fillMaxWidth().testTag("helper-stories"), contentPadding = PaddingValues(horizontal = 12.dp, vertical = 6.dp), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        // Teams come first: one circle stands for many helpers, and the helpers that belong to it keep their own circles after.
        items(teams, key = { "team-${it.id}" }) { t -> TeamCircle(t, TeamWords.describe(w, t), onOpenTeam) }
        items(stories, key = { it.id }) { s ->
            val item = work.firstOrNull { it.id == s.id }
            val description = if (item?.own == true) listOf("HQ", s.caption, item.title).filter { it.isNotBlank() }.joinToString(", ") else describe(w, s)
            StoryCircle(s, description, if (s.toWork) { _ -> go(Place.Work) } else onOpen)
        }
    }
}

/** What a screen reader says for a circle: who, which agent, how much allowance is left and whether it waits. */
private fun describe(w: Words, s: Story): String {
    val left = s.leftPercent?.let { w.s(R.string.story_allowance_left, "$it%") }
    val waiting = if (s.waiting) w.s(R.string.sessions_status_blocked) else null
    return listOfNotNull(s.caption, left, waiting).joinToString(", ")
}

@Composable
private fun StoryCircle(s: Story, description: String, onOpen: (String) -> Unit) {
    val ring = ringColor(s.tone)
    Column(
        Modifier.width(ItemWidth).heightIn(min = 48.dp).clip(RoundedCornerShape(12.dp)).clickable(role = Role.Button) { onOpen(s.id) }
            .semantics { contentDescription = description }.testTag("story-${s.id}"),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Box(Modifier.size(CircleSize), contentAlignment = Alignment.Center) {
            Canvas(Modifier.size(CircleSize).clearAndSetSemantics {}) {
                val stroke = RingWidth.toPx()
                val inset = stroke / 2
                val arc = Size(size.width - stroke, size.height - stroke)
                drawCircle(Mts.Hairline, style = Stroke(stroke), radius = arc.width / 2)
                s.leftPercent?.let { left ->
                    drawArc(ring, startAngle = -90f, sweepAngle = 360f * HelperStories.sweepFraction(left), useCenter = false, topLeft = Offset(inset, inset), size = arc, style = Stroke(stroke, cap = StrokeCap.Round))
                }
            }
            Box(Modifier.size(CircleSize - RingWidth * 2 - 4.dp).clip(CircleShape).background(Mts.Surface200), contentAlignment = Alignment.Center) {
                Text(s.initials, style = HqType.BodyBold, color = Mts.Ink, modifier = Modifier.clearAndSetSemantics {})
            }
            if (s.waiting) Box(Modifier.align(Alignment.TopEnd).size(14.dp).clip(CircleShape).background(Mts.BrandBlue).clearAndSetSemantics {})
        }
        Text(s.caption, style = HqType.Caption, color = if (s.waiting) Mts.BrandBlue else Mts.InkMuted, maxLines = 1, overflow = TextOverflow.Ellipsis, textAlign = TextAlign.Center, modifier = Modifier.padding(top = 2.dp).clearAndSetSemantics {})
    }
}

private fun ringColor(tone: LaneTone): Color = when (tone) {
    LaneTone.Ok -> Mts.BrandGreen
    LaneTone.Warn -> Mts.Amber
    LaneTone.Danger -> Mts.Danger
    LaneTone.Unknown -> Mts.Line
}

/** What a tapped circle opens: what the helper works on, where, on which computer, and what is left of its allowance. Back or the dim closes it. */
@Composable
fun HelperDetailSheet(sessions: SessionsUi, actions: ChatActions, onOpenHelper: (String) -> Unit = {}) {
    val s = sessions.opened ?: return
    val w = rememberWords()
    val drag = rememberSheetDrag(actions.onCloseSessions)
    SheetBackHandler(drag)
    val name = SessionsReducer.name(s, stringResource(R.string.sessions_unnamed))
    Box(Modifier.fillMaxSize().testTag("helper-detail")) {
        SheetScrim(drag)
        Column(Modifier.align(Alignment.BottomCenter).fillMaxWidth().padding(top = sheetTop(SheetTop)).sheetDrag(drag).clip(SheetShape).background(Mts.Surface100).navigationBarsPadding()) {
            Box(Modifier.padding(top = 12.dp, bottom = 12.dp).size(width = 32.dp, height = 4.dp).align(Alignment.CenterHorizontally).background(Mts.Line, RoundedCornerShape(2.dp)))
            Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, bottom = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text(name, style = HqType.H2, color = Mts.Ink, maxLines = 2, overflow = TextOverflow.Ellipsis)
                    Text(HelperWords.agentName(w, s.harness), style = HqType.BodySm, color = Mts.InkMuted)
                }
                Box(Modifier.heightIn(min = 48.dp).clickable(role = Role.Button, onClick = { drag.dismiss() }).padding(horizontal = 12.dp), contentAlignment = Alignment.Center) {
                    Text(stringResource(R.string.close), style = HqType.BodyBold, color = Mts.Ink)
                }
            }
            Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                for ((label, value) in detailFacts(w, s, sessions)) DetailFact(label, value)
            }
            Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                // Its screen, answers, steering and Stop, over the chat.
                OutlineButton(stringResource(R.string.peek_answer_or_stop)) { onOpenHelper(s.id) }
                val stopLabel = stringResource(R.string.sessions_stop_watching_named, name)
                OutlineButton(stringResource(R.string.sessions_stop_watching), enabled = s.id !in sessions.busy, modifier = Modifier.semantics { contentDescription = stopLabel }) { actions.onStopWatching(s.id) }
            }
        }
    }
}

@Composable
private fun DetailFact(label: String, value: String) {
    Column(Modifier.fillMaxWidth()) {
        Text(label, style = HqType.Caption, color = Mts.InkMuted)
        Text(value, style = HqType.Body, color = Mts.Ink)
    }
}

/** The facts under a helper's name, label first. A fact the server did not give is left out, not shown empty. */
internal fun detailFacts(w: Words, s: WatchedSession, sessions: SessionsUi): List<Pair<String, String>> {
    val doing = s.goal.ifBlank { s.taskTitle ?: s.taskDisplayId.orEmpty() }.ifBlank { w.s(R.string.helper_detail_no_goal) }
    val folder = HelperStories.folder(s)
    val where = listOf(folder, s.cwd).filter { it.isNotBlank() }.distinct().joinToString("\n")
    val allowance = Lanes.lineFor(sessions.lanes, s.harness).let { laneHead(w, it) }
    return listOfNotNull(
        w.s(R.string.helper_detail_status) to w.s(statusWords(s)),
        w.s(R.string.helper_detail_doing) to doing,
        where.takeIf { it.isNotBlank() }?.let { w.s(R.string.helper_detail_where) to it },
        w.s(R.string.helper_detail_host) to HelperWords.placeName(w, s.host).replaceFirstChar(Char::uppercase),
        w.s(R.string.helper_detail_allowance) to allowance,
    )
}
