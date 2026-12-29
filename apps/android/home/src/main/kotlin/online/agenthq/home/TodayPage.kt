package online.agenthq.home

import androidx.compose.foundation.rememberOverscrollEffect
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.ScrollableDefaults
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.sp

private val PanelHeadingSize = 16.sp
private val PanelDetailSize = 14.sp

@Composable
internal fun TodayPage(
    rows: TodayRows,
    mode: Mode,
    reduceMotion: Boolean,
    setMode: (Mode) -> Unit,
    modifier: Modifier = Modifier.fillMaxSize(),
    status: (@Composable () -> Unit)? = null,
    replacePanels: Boolean = false,
    widgets: (@Composable () -> Unit)? = null,
    connecting: Boolean = false,
    open: (HqDestination) -> Unit,
) {
    val title = stringResource(R.string.today)
    LazyColumn(
        modifier.semantics { paneTitle = title },
        verticalArrangement = Arrangement.spacedBy(Tokens.Gap),
        overscrollEffect = if (reduceMotion) null else rememberOverscrollEffect(),
        flingBehavior = if (reduceMotion) NoScrollFling else ScrollableDefaults.flingBehavior(),
    ) {
        if (status != null) item { status() }
        item { ModePills(mode, setMode) }
        if (replacePanels) {
            if (widgets != null) item { widgets() }
        } else {
            when (rows) {
                // While connecting, the status card above already says so.
                TodayRows.Unreachable -> if (!connecting) item { PanelDetail(stringResource(R.string.hq_unreachable)) }
                is TodayRows.Panels -> {
                    if (mode.visibility().needsYouFirst) item { ApprovalPanel(rows, open) }
                    item { AgentsPanel(rows, open) }
                    if (!mode.visibility().needsYouFirst) item { ApprovalPanel(rows, open) }
                    item { TasksPanel(rows, open) }
                    rows.digest?.let { digest -> item { DigestPanel(digest) } }
                }
            }
        }
    }
}

@Composable
private fun ApprovalPanel(rows: TodayRows.Panels, open: (HqDestination) -> Unit) {
    Panel(R.string.panel_needs_you, onClick = { open(HqDestination.INBOX) }) {
        PanelDetail(
            if (rows.approvals == 0) stringResource(R.string.panel_nothing_waiting)
            else pluralStringResource(R.plurals.panel_waiting_count, rows.approvals, rows.approvals),
        )
        rows.newestApprovalTitle?.let { PanelDetail(it) }
    }
}

@Composable
private fun TasksPanel(rows: TodayRows.Panels, open: (HqDestination) -> Unit) {
    Panel(R.string.panel_tasks, onClick = { open(HqDestination.TASKS) }) {
        PanelDetail(
            if (rows.runningTasks == 0) stringResource(R.string.panel_no_tasks)
            else pluralStringResource(R.plurals.panel_running_count, rows.runningTasks, rows.runningTasks),
        )
        rows.activeTaskTitle?.let { PanelDetail(it) }
    }
}

@Composable
private fun AgentsPanel(rows: TodayRows.Panels, open: (HqDestination) -> Unit) {
    val openChat = { open(HqDestination.CHAT) }
    Panel(R.string.panel_agents, onClick = openChat.takeIf { rows.agents.isEmpty() }) {
        val counts = rows.agentCounts
        PanelDetail(
            if (counts.working + counts.idle + counts.waiting == 0) stringResource(R.string.panel_no_helpers)
            else stringResource(R.string.agent_counts, counts.working, counts.idle, counts.waiting),
        )
        rows.agents.forEach { AgentPanelItem(it, openChat) }
    }
}

@Composable
private fun AgentPanelItem(agent: AgentPanelRow, open: () -> Unit) {
    val status = stringResource(agent.state.label)
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(Tokens.SmallRadius))
            .clickable(role = Role.Button, onClick = open).heightIn(min = Tokens.TouchTarget),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(Tokens.Gap),
    ) {
        Box(Modifier.size(Tokens.Gap).background(agent.state.color, CircleShape)
            .semantics { contentDescription = status })
        Column {
            agent.name?.let { PanelDetail(it) }
            agent.taskTitle?.let { PanelDetail(it) }
        }
    }
}

@Composable
private fun DigestPanel(rows: DigestPanelRows) {
    Panel(R.string.panel_digest) {
        when (rows) {
            is DigestPanelRows.Total -> PanelDetail(pluralStringResource(R.plurals.digest_count, rows.count, rows.count))
            is DigestPanelRows.Counts -> rows.perApp.forEach {
                PanelDetail(stringResource(R.string.digest_app_count, it.appName, it.count))
            }
            is DigestPanelRows.Groups -> rows.groups.forEach { group ->
                BasicText(group.appName, style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Ink, fontSize = PanelDetailSize))
                group.titles.forEach { PanelDetail(it) }
            }
        }
    }
}

@Composable
private fun Panel(title: Int, onClick: (() -> Unit)? = null, content: @Composable ColumnScope.() -> Unit) {
    val shape = RoundedCornerShape(Tokens.LargeRadius)
    val click = if (onClick == null) Modifier else Modifier.clickable(role = Role.Button, onClick = onClick)
    Column(
        Modifier.fillMaxWidth().clip(shape).background(Tokens.Panel.copy(alpha = Tokens.PanelOpacity))
            .border(Tokens.PanelBorder, Tokens.Hairline, shape).then(click)
            .heightIn(min = Tokens.TouchTarget).padding(Tokens.Inset),
        verticalArrangement = Arrangement.spacedBy(Tokens.Gap),
    ) {
        BasicText(stringResource(title), Modifier.semantics { heading() },
            TextStyle(fontFamily = Tokens.Font, color = Tokens.Ink, fontSize = PanelHeadingSize))
        content()
    }
}

@Composable
internal fun PanelDetail(text: String, modifier: Modifier = Modifier) {
    BasicText(text, modifier, TextStyle(fontFamily = Tokens.Font, color = Tokens.Muted, fontSize = PanelDetailSize))
}
