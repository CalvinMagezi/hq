package online.agenthq.home

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.tooling.preview.Preview

private const val PREVIEW_NOW = 1_800_000_000_000L

@Preview
@Composable
private fun TodayPreview() = TodaySample(locked = false, mode = Mode.Normal)

@Preview
@Composable
private fun LockedTodayPreview() = TodaySample(locked = true, mode = Mode.Meeting)

@Composable
private fun TodaySample(locked: Boolean, mode: Mode) {
    val agent = stringResource(R.string.preview_agent_name)
    val task = stringResource(R.string.preview_task_title)
    val approval = stringResource(R.string.preview_approval_title)
    val digestApp = stringResource(R.string.preview_digest_app)
    val digestTitle = stringResource(R.string.preview_digest_title)
    val source = remember(digestApp, digestTitle) {
        FakeDigestSource(DigestState.Rows(listOf(DigestGroup(digestApp, listOf(digestTitle)))))
    }
    val actingSource = remember { FakeActingSource(true) }
    val digest by source.rows.collectAsState(DigestState.Unavailable)
    val acting by actingSource.acting.collectAsState(false)
    val state = HqState(
        1, listOf(HqAgent(AgentState.WORKING, agent, task)), PREVIEW_NOW,
        activeTaskTitle = task, newestApprovalTitle = approval, tasksRunning = 1,
    )
    Column(Modifier.fillMaxSize().background(Tokens.Ground).padding(Tokens.Inset)) {
        ActingChipSlot(acting) {}
        TodayPage(todayRows(state, digest, locked, PREVIEW_NOW), mode, reduceMotion = true, {}, {})
    }
}
