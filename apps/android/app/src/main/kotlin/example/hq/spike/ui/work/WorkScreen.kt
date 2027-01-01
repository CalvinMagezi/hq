package example.hq.spike.ui.work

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
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.GoalRow
import example.hq.spike.data.Watched
import example.hq.spike.data.WorkItem
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.shell.NotAnsweringLine
import example.hq.spike.ui.shell.Place
import example.hq.spike.ui.shell.ReselectEffect
import example.hq.spike.ui.shell.SkeletonCards
import example.hq.spike.ui.shell.Words
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import java.time.LocalDateTime
import java.time.ZoneOffset
import kotlinx.coroutines.delay

/**
 * The Work place: what is running beside the main chat, one row each, and a way to the topics under it. Running things
 * only: a finished job's answer is in the chat, and nothing here is a backlog.
 *
 * A waiting row's button leads to [onAnswer], the one place requests are answered. [newAnswers] is how many topics have an
 * answer not yet looked at.
 */
@Composable
fun WorkScreen(state: WorkUi, onOpen: (WorkItem) -> Unit, onAnswer: () -> Unit, onTopics: () -> Unit, newAnswers: Int = 0, onRetry: () -> Unit = {}, onStop: (Watched) -> Unit = {}, onGoals: (String?) -> Unit = {}, onNewGoal: () -> Unit = {}) {
    val context = LocalContext.current
    val w = remember(context) { Words.of(context) }
    // The rows say how long each thing has run, which moves on while the list itself stays the same.
    val now by produceState(utcNow()) { while (true) { value = utcNow(); delay(AGE_EVERY_MS) } }
    val list = rememberLazyListState()
    ReselectEffect(Place.Work, list)
    Column(Modifier.fillMaxSize()) {
        if (state.failed) NotAnsweringLine(stringResource(R.string.work_failed), onRetry)
        if (!state.loaded) {
            Box(Modifier.weight(1f).fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp)) { if (!state.failed) SkeletonCards() }
        } else if (state.items.isEmpty() && state.watched.isEmpty() && state.goals.isEmpty() && state.failed) {
            // The line above says HQ could not be asked; an old "nothing running" would say otherwise.
            Box(Modifier.weight(1f).fillMaxWidth())
        } else if (state.items.isEmpty() && state.watched.isEmpty() && state.goals.isEmpty()) {
            Column(Modifier.weight(1f).fillMaxWidth().padding(horizontal = 32.dp), verticalArrangement = Arrangement.Center, horizontalAlignment = Alignment.CenterHorizontally) {
                Text(stringResource(R.string.work_none_title), style = HqType.BodyBold, color = Mts.Ink, modifier = Modifier.semantics { heading() })
                Text(stringResource(R.string.work_none_body), Modifier.padding(top = 8.dp), style = HqType.BodySm, color = Mts.InkMuted, textAlign = TextAlign.Center)
            }
        } else {
            LazyColumn(Modifier.weight(1f), state = list, contentPadding = PaddingValues(vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                if (state.goals.isNotEmpty()) {
                    item(key = "goals") { GoalsHeader(onAll = { onGoals(null) }, onNew = onNewGoal) }
                    items(state.goals, key = { "goal:${it.id}" }) { goal -> GoalCard(goal, onOpen = { onGoals(goal.id) }, onAnswer = onAnswer) }
                    if (state.items.isNotEmpty()) item(key = "running") { SectionName(stringResource(R.string.work_running_now), Modifier.padding(horizontal = 16.dp)) }
                }
                items(state.items, key = { (if (it.job) "job:" else "helper:") + it.id }) { item -> WorkRow(w, item, now, onOpen, onAnswer) }
                if (state.watched.isNotEmpty()) item(key = "watching") {
                    Column(Modifier.padding(horizontal = 16.dp)) {
                        SectionName(stringResource(R.string.work_watching))
                        if (state.stopFailed) Text(stringResource(R.string.work_watch_stop_failed), style = HqType.Caption, color = Mts.Amber)
                    }
                }
                items(state.watched, key = { "watched:${it.source}:${it.id}" }) { item -> WatchedRow(item, onStop) }
            }
        }
        if (state.goals.isEmpty()) GoalsDoor(onOpen = { onGoals(null) }, onNew = onNewGoal)
        TopicsDoor(newAnswers, onTopics)
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun WorkRow(w: Words, item: WorkItem, now: LocalDateTime, onOpen: (WorkItem) -> Unit, onAnswer: () -> Unit) {
    val shape = RoundedCornerShape(18.dp)
    Column(
        Modifier.padding(horizontal = 16.dp).fillMaxWidth().clip(shape).background(Mts.Surface100).border(1.dp, Mts.Line, shape)
            .clickable(role = Role.Button, onClickLabel = stringResource(R.string.stream_open)) { onOpen(item) }
            .padding(start = 16.dp, end = 8.dp, top = 14.dp, bottom = 4.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(WorkWords.title(w, item), style = HqType.BodyBold, color = Mts.Ink, maxLines = 2, overflow = TextOverflow.Ellipsis)
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            if (item.waiting) Box(Modifier.size(8.dp).clip(CircleShape).background(Mts.Amber))
            else if (!item.idle) CircularProgressIndicator(Modifier.size(12.dp), color = Mts.BrandGreen, strokeWidth = 2.dp)
            Text(WorkWords.doing(w, item), style = HqType.BodySm, color = if (item.waiting) Mts.Amber else Mts.Ink, maxLines = 2, overflow = TextOverflow.Ellipsis)
        }
        // Wraps when large text leaves no room for both on one line.
        FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, itemVerticalAlignment = Alignment.CenterVertically) {
            Text(WorkWords.who(w, item, now), style = HqType.Caption, color = Mts.InkMuted)
            val label = stringResource(if (item.waiting) R.string.work_answer_inbox else R.string.stream_open)
            Box(
                Modifier.heightIn(min = 48.dp).clip(RoundedCornerShape(12.dp)).clickable(role = Role.Button) { if (item.waiting) onAnswer() else onOpen(item) }.padding(horizontal = 8.dp),
                contentAlignment = Alignment.Center,
            ) { Text(label, style = HqType.BodySmBold, color = Mts.BrandBlue) }
        }
    }
}

/** One watch or routine: what it waits for, how often it looks, and the way to end it (two taps, so a stray one does not). */
@Composable
private fun WatchedRow(item: Watched, onStop: (Watched) -> Unit) {
    val shape = RoundedCornerShape(18.dp)
    var sure by remember(item.id) { mutableStateOf(false) }
    LaunchedEffect(sure) { if (sure) { delay(SURE_FOR_MS); sure = false } }
    Column(
        Modifier.padding(horizontal = 16.dp).fillMaxWidth().clip(shape).background(Mts.Surface100).border(1.dp, Mts.Line, shape)
            .padding(start = 16.dp, end = 8.dp, top = 12.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Text(item.title, style = HqType.BodyBold, color = Mts.Ink, maxLines = 2, overflow = TextOverflow.Ellipsis)
        val about = when {
            item.about.isEmpty() -> ""
            item.source == "watch" -> stringResource(R.string.work_watch_until_found, item.about)
            item.source == "routine" -> stringResource(R.string.work_watch_runs, item.about)
            else -> item.about
        }
        if (about.isNotEmpty()) Text(about, style = HqType.BodySm, color = Mts.Ink, maxLines = 3, overflow = TextOverflow.Ellipsis)
        if (item.problem.isNotEmpty()) Text(item.problem, style = HqType.Caption, color = Mts.Amber, maxLines = 3, overflow = TextOverflow.Ellipsis)
        val whenever = listOfNotNull(
            when {
                item.everyMinutes >= 120 -> stringResource(R.string.work_watch_every_hour, ((item.everyMinutes + 30) / 60).toString())
                item.everyMinutes > 0 -> stringResource(R.string.work_watch_every_min, item.everyMinutes.toString())
                else -> null
            },
            if (item.last.isEmpty()) null else stringResource(if (item.pauses) R.string.work_watch_ran else R.string.work_watch_found, item.last),
            if (item.until.isEmpty()) null else stringResource(R.string.work_watch_ends, item.until),
        ).joinToString(" · ")
        if (whenever.isNotEmpty()) Text(whenever, style = HqType.Caption, color = Mts.InkMuted)
        val label = stringResource(
            when {
                sure && item.pauses -> R.string.work_watch_pause_sure
                sure -> R.string.work_watch_stop_sure
                item.pauses -> R.string.work_watch_pause
                else -> R.string.work_watch_stop
            },
        )
        Box(
            Modifier.align(Alignment.End).heightIn(min = 48.dp).clip(RoundedCornerShape(12.dp))
                .clickable(role = Role.Button) { if (sure) { sure = false; onStop(item) } else sure = true }.padding(horizontal = 8.dp),
            contentAlignment = Alignment.Center,
        ) { Text(label, style = HqType.BodySmBold, color = Mts.BrandBlue) }
    }
}

private const val SURE_FOR_MS = 4_000L
private const val AGE_EVERY_MS = 30_000L

private fun utcNow(): LocalDateTime = LocalDateTime.now(ZoneOffset.UTC)

@Composable
private fun SectionName(name: String, modifier: Modifier = Modifier) =
    Text(name, style = HqType.BodySmBold, color = Mts.Ink, modifier = modifier.semantics { heading() })

@Composable
private fun LinkButton(label: String, onClick: () -> Unit) {
    Box(
        Modifier.heightIn(min = 48.dp).clip(RoundedCornerShape(12.dp)).clickable(role = Role.Button, onClick = onClick).padding(horizontal = 8.dp),
        contentAlignment = Alignment.Center,
    ) { Text(label, style = HqType.BodySmBold, color = Mts.BrandBlue) }
}

/** Over the goals: the way to set one, and to the page with every goal, met and idea alike. */
@Composable
private fun GoalsHeader(onAll: () -> Unit, onNew: () -> Unit) {
    Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        SectionName(stringResource(R.string.goals_title), Modifier.weight(1f))
        LinkButton(stringResource(R.string.work_goals_new), onNew)
        LinkButton(stringResource(R.string.goals_back), onAll)
    }
}

/** One goal: where it stands, and one tap to its page (steps, Pause, Start again and Steer). */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun GoalCard(goal: GoalRow, onOpen: () -> Unit, onAnswer: () -> Unit) {
    val shape = RoundedCornerShape(18.dp)
    Column(
        Modifier.padding(horizontal = 16.dp).fillMaxWidth().clip(shape).background(Mts.Surface100).border(1.dp, Mts.Line, shape)
            .clickable(role = Role.Button, onClickLabel = stringResource(R.string.stream_open), onClick = onOpen)
            .padding(start = 16.dp, end = 8.dp, top = 14.dp, bottom = 4.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(goal.title, style = HqType.BodyBold, color = Mts.Ink, maxLines = 2, overflow = TextOverflow.Ellipsis)
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            if (goal.waiting) Box(Modifier.size(8.dp).clip(CircleShape).background(Mts.Amber))
            val state = stringResource(if (goal.waiting) R.string.goals_state_waiting_on_you else goalState(goal))
            val words = if (goal.total > 0) stringResource(R.string.work_goals_progress, state, goal.done.toString(), goal.total.toString()) else state
            Text(words, style = HqType.BodySm, color = if (goal.waiting) Mts.Amber else Mts.Ink)
        }
        FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
            if (goal.waiting) LinkButton(stringResource(R.string.work_answer_inbox), onAnswer)
            LinkButton(stringResource(R.string.stream_open), onOpen)
        }
    }
}

/** "Running" says nothing about whether anyone is on it, so what is happening now is said first. */
private fun goalState(goal: GoalRow) = when (goal.now) {
    "working" -> R.string.goals_now_working
    "out_of_starts" -> R.string.goals_state_stopped
    "on_hold" -> R.string.goals_state_on_hold
    "idle" -> R.string.goals_state_idle
    else -> when (goal.state) {
        "ready" -> R.string.goals_state_ready
        "waiting_outside" -> R.string.goals_state_waiting_outside
        "paused" -> R.string.goals_state_paused
        else -> R.string.goals_state_active
    }
}

/** With no goal in hand: the way to set one, and to the page where the met ones and the ideas are. */
@Composable
private fun GoalsDoor(onOpen: () -> Unit, onNew: () -> Unit) {
    HorizontalDivider(Modifier.padding(horizontal = 16.dp), color = Mts.Line)
    Row(
        Modifier.fillMaxWidth().clickable(role = Role.Button, onClick = onOpen).padding(start = 18.dp, end = 8.dp, top = 6.dp, bottom = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(stringResource(R.string.goals_title), style = HqType.BodyBold, color = Mts.Ink)
            Text(stringResource(R.string.work_goals_sub), style = HqType.Caption, color = Mts.InkMuted)
        }
        LinkButton(stringResource(R.string.work_goals_new), onNew)
    }
}

/** Past talk is filed by topic behind this row: HQ does the filing, so it is a place to look things up, not to live in. */
@Composable
private fun TopicsDoor(newAnswers: Int, onTopics: () -> Unit) {
    HorizontalDivider(Modifier.padding(horizontal = 16.dp), color = Mts.Line)
    Row(
        Modifier.fillMaxWidth().clickable(role = Role.Button, onClick = onTopics).padding(horizontal = 18.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(stringResource(R.string.place_topics), style = HqType.BodyBold, color = Mts.Ink)
            if (newAnswers > 0) Text(pluralStringResource(R.plurals.work_topics_new, newAnswers, newAnswers.toString()), style = HqType.Caption, color = Mts.BrandGreen)
            else Text(stringResource(R.string.work_topics_sub), style = HqType.Caption, color = Mts.InkMuted)
        }
        Icon(HqIcons.Topic, null, Modifier.size(20.dp), tint = Mts.InkMuted)
    }
}
