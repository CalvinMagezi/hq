package example.hq.spike.ui.inbox

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import example.hq.spike.R
import example.hq.spike.data.HqClient.TaskItem
import example.hq.spike.ui.chat.ChatActions
import example.hq.spike.ui.chat.SessionRow
import example.hq.spike.ui.chat.SessionsUi
import example.hq.spike.ui.helpers.OutlineButton
import example.hq.spike.ui.shell.Words
import example.hq.spike.ui.shell.rememberWords
import example.hq.spike.ui.tasks.TasksLogic
import example.hq.spike.ui.tasks.TasksUi
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

/** The words and order of the Tasks pane in the Needs-you sheet, pure so they are tested without a phone. */
object WorkPaneWords {
    private val ORDER = listOf("blocked", "ready_for_review", "in_progress", "to_do")

    /** The tasks that are not done, the ones that need the owner first (stuck, then ready to check), then by priority. Sub-tasks and put-away tasks are left out. */
    fun openTasks(tasks: List<TaskItem>): List<TaskItem> =
        tasks.filter { TasksLogic.open(it) && it.archivedAt == null }
            .sortedWith(compareBy<TaskItem> { ORDER.indexOf(it.status).let { i -> if (i < 0) ORDER.size else i } }.then(TasksLogic.byUrgency))

    /** Whether the owner is the one holding a task up: it is stuck, or it waits to be checked. */
    fun needsOwner(task: TaskItem): Boolean = task.status == "blocked" || task.status == "ready_for_review"

    /** The second line of a task row: where the task stands, in the Tasks screen's own words. */
    fun status(w: Words, task: TaskItem): String = TasksLogic.statusWords(w, task.status)
}

/** Where the two "doors" at the foot of the Tasks and Helpers panes lead: the full screens, which stay reachable as before. */
class WorkDoors(val onTasks: () -> Unit, val onHelpers: () -> Unit)

/** What HQ is working on: the open tasks, each opening its task page over the sheet, and the way to the whole Tasks screen. */
@Composable
internal fun TasksPane(ui: TasksUi, onOpen: (TaskItem) -> Unit, doors: WorkDoors, onTryAgain: () -> Unit = {}) {
    val w = rememberWords()
    val open = WorkPaneWords.openTasks(ui.tasks)
    LazyColumn(Modifier.fillMaxSize().testTag("tasks-pane"), contentPadding = PaddingValues(bottom = 24.dp)) {
        if (ui.unanswered) item(key = "unanswered") { example.hq.spike.ui.shell.NotAnsweringLine(stringResource(R.string.tasks_offline_line), onTryAgain) }
        else if (open.isEmpty() && ui.loaded) item(key = "none") { Text(stringResource(R.string.chat_pane_no_tasks), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(16.dp)) }
        items(open, key = { it.id }) { task -> TaskRow(task, WorkPaneWords.status(w, task), onOpen) }
        item(key = "doors") { DoorsRow(doors) }
    }
}

@Composable
private fun TaskRow(task: TaskItem, status: String, onOpen: (TaskItem) -> Unit) {
    val owner = WorkPaneWords.needsOwner(task)
    Column(
        Modifier.fillMaxWidth().testTag("task-row").heightIn(min = 60.dp).drawBehind { drawLine(Mts.Hairline, Offset(0f, size.height), Offset(size.width, size.height), 1.dp.toPx()) }
            .clickable(role = Role.Button) { onOpen(task) }.padding(horizontal = 16.dp, vertical = 10.dp),
        verticalArrangement = Arrangement.Center,
    ) {
        Text(task.title, style = HqType.BodyBold, color = Mts.Ink, maxLines = 2, overflow = TextOverflow.Ellipsis)
        Text(status, style = if (owner) HqType.BodySmBold else HqType.BodySm, color = if (owner) Mts.Ink else Mts.InkMuted, maxLines = 1)
    }
}

/**
 * Who may act: the agents this chat watches, each with the switch that lets HQ answer its prompts. The rows are the ones the chat's
 * agents sheet lists, so a switch here and a switch there are the same switch. When HQ refuses a switch, the chat's own line says why
 * through the shell's snackbar, which shows over the sheet.
 */
@Composable
internal fun HelpersPane(sessions: SessionsUi, actions: ChatActions, doors: WorkDoors) {
    LaunchedEffect(Unit) { actions.onRefreshSessions() }
    LazyColumn(Modifier.fillMaxSize().testTag("helpers-pane"), contentPadding = PaddingValues(bottom = 24.dp)) {
        item(key = "head") {
            Text(stringResource(R.string.sessions_title).uppercase(), style = HqType.Group.copy(letterSpacing = 0.06.em), color = Mts.InkMuted, modifier = Modifier.padding(start = 16.dp, top = 12.dp, end = 16.dp))
        }
        item(key = "note") { Text(stringResource(R.string.sessions_drive_note), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp)) }
        if (sessions.live.isEmpty()) item(key = "none") { Text(stringResource(R.string.sessions_empty), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(16.dp)) }
        items(sessions.live, key = { it.id }) { s -> SessionRow(s, busy = s.id in sessions.busy, actions) }
        item(key = "doors") { DoorsRow(doors) }
    }
}

/** "Where HQ and its helpers work": one way to each full screen, at the foot of both panes. */
@Composable
private fun DoorsRow(doors: WorkDoors) {
    Column(Modifier.fillMaxWidth().padding(16.dp).testTag("doors"), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(stringResource(R.string.inbox_doors_label), style = HqType.BodySm, color = Mts.InkMuted)
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlineButton(stringResource(R.string.inbox_door_tasks), Modifier.weight(1f), onClick = doors.onTasks)
            OutlineButton(stringResource(R.string.inbox_door_helpers), Modifier.weight(1f), onClick = doors.onHelpers)
        }
    }
}
