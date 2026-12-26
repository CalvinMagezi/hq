package example.hq.spike.ui.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import example.hq.spike.R
import example.hq.spike.data.LinkedTask
import example.hq.spike.data.OpenWork
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

private const val BLOCKED = "blocked"
private const val REVIEW = "ready_for_review"

/** How many tasks the box names before it only counts the rest. */
private const val SHOWN = 3

/** The tasks of a topic that are stuck or wait to be looked at, in the order HQ sent them (the owner's first). */
object TopicOpenWork {
    fun left(tasks: List<LinkedTask>): List<LinkedTask> = tasks.filter { it.status == BLOCKED || it.status == REVIEW }
}

/** A topic row's line: the task to look at, and how many more there are. */
@Composable
internal fun openWorkLine(work: OpenWork): String {
    val line = stringResource(if (work.status == REVIEW) R.string.topic_open_line_review else R.string.topic_open_line_blocked, work.title)
    return if (work.count > 1) stringResource(R.string.topic_open_line_more, line, work.count - 1) else line
}

/**
 * "Still open", at the top of a topic's chat: each task with why it is still there. A tap asks HQ about it. The question names the task by its
 * id only, so a title someone else wrote is never sent as the owner's own words.
 */
@Composable
internal fun OpenWorkBox(tasks: List<LinkedTask>, onSay: (String) -> Unit) = OpenTasks(tasks, SHOWN, onMore = null, onSay)

/** The same beside the box: it names one task, and a tap on the count shows the others, so it never pushes the last words off the screen. */
@Composable
internal fun OpenWorkBeside(tasks: List<LinkedTask>, onSay: (String) -> Unit) {
    var opened by remember { mutableStateOf(false) }
    if (opened) OpenWorkBox(tasks, onSay) else OpenTasks(tasks, 1, onMore = { opened = true }, onSay)
}

@Composable
private fun OpenTasks(tasks: List<LinkedTask>, named: Int, onMore: (() -> Unit)?, onSay: (String) -> Unit) {
    val left = TopicOpenWork.left(tasks)
    if (left.isEmpty()) return
    val shape = RoundedCornerShape(12.dp)
    Column(Modifier.fillMaxWidth().clip(shape).background(Mts.Surface100).border(1.dp, Mts.Hairline, shape).padding(vertical = 6.dp)) {
        Text(
            stringResource(R.string.topic_open_title).uppercase(), style = HqType.Group.copy(letterSpacing = 0.06.em), color = Mts.InkMuted,
            modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp).semantics { heading() },
        )
        left.take(named).forEach { task -> OpenTask(task, onSay) }
        val rest = left.size - named
        val more = if (onMore != null) Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(role = Role.Button, onClick = onMore).wrapContentHeight() else Modifier
        if (rest > 0) Text(pluralStringResource(R.plurals.topic_open_rest, rest, rest), style = HqType.Caption, color = Mts.InkMuted, modifier = more.padding(horizontal = 14.dp, vertical = 8.dp))
    }
}

@Composable
private fun OpenTask(task: LinkedTask, onSay: (String) -> Unit) {
    val review = task.status == REVIEW
    val ask = stringResource(if (review) R.string.topic_open_ask_review else R.string.topic_open_ask_blocked, task.displayId)
    val waiting = task.waitingOn?.takeIf { it.isNotBlank() && !it.equals("owner", ignoreCase = true) }
    val why = when {
        task.needsOwner -> stringResource(R.string.topic_open_yours)
        review -> stringResource(R.string.topic_open_review)
        waiting != null -> stringResource(R.string.topic_open_blocked_on, waiting)
        else -> stringResource(R.string.topic_open_blocked)
    }
    Column(
        Modifier.fillMaxWidth().heightIn(min = 56.dp).clickable(role = Role.Button, onClickLabel = ask) { onSay(ask) }.padding(horizontal = 14.dp, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        Text(task.title, style = HqType.BodySmBold, color = Mts.Ink, maxLines = 2, overflow = TextOverflow.Ellipsis)
        Text(why, style = HqType.Caption, color = if (task.needsOwner) Mts.Amber else Mts.InkMuted, maxLines = 2, overflow = TextOverflow.Ellipsis)
    }
}
