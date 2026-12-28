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
fun WorkScreen(state: WorkUi, onOpen: (WorkItem) -> Unit, onAnswer: () -> Unit, onTopics: () -> Unit, newAnswers: Int = 0, onRetry: () -> Unit = {}) {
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
        } else if (state.items.isEmpty() && state.failed) {
            // The line above says HQ could not be asked; an old "nothing running" would say otherwise.
            Box(Modifier.weight(1f).fillMaxWidth())
        } else if (state.items.isEmpty()) {
            Column(Modifier.weight(1f).fillMaxWidth().padding(horizontal = 32.dp), verticalArrangement = Arrangement.Center, horizontalAlignment = Alignment.CenterHorizontally) {
                Text(stringResource(R.string.work_none_title), style = HqType.BodyBold, color = Mts.Ink, modifier = Modifier.semantics { heading() })
                Text(stringResource(R.string.work_none_body), Modifier.padding(top = 8.dp), style = HqType.BodySm, color = Mts.InkMuted, textAlign = TextAlign.Center)
            }
        } else {
            LazyColumn(Modifier.weight(1f), state = list, contentPadding = PaddingValues(vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                items(state.items, key = { (if (it.job) "job:" else "helper:") + it.id }) { item -> WorkRow(w, item, now, onOpen, onAnswer) }
            }
        }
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
            else CircularProgressIndicator(Modifier.size(12.dp), color = Mts.BrandGreen, strokeWidth = 2.dp)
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

private const val AGE_EVERY_MS = 30_000L

private fun utcNow(): LocalDateTime = LocalDateTime.now(ZoneOffset.UTC)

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
