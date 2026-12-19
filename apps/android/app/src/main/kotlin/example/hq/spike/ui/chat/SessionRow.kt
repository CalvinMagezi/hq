package example.hq.spike.ui.chat

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.WatchedSession
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

private val TouchTarget = 48.dp

/** One watched agent in the Helpers pane: its name and state, and a Stop watching word. HQ drives every helper, so there is no switch. */
@Composable
internal fun SessionRow(s: WatchedSession, busy: Boolean, actions: ChatActions) {
    val name = SessionsReducer.name(s, stringResource(R.string.sessions_unnamed))
    val status = stringResource(statusWords(s))
    val line = listOfNotNull(s.harness.takeIf { it.isNotBlank() && it != name }, s.taskTitle ?: s.taskDisplayId, status).joinToString(" · ")
    val stopLabel = stringResource(R.string.sessions_stop_watching_named, name)
    Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp), horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Text(name, style = HqType.BodyBold, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(line, style = HqType.BodySm, color = if (s.needsAnswer) Mts.BrandBlue else Mts.InkMuted, maxLines = 1, overflow = TextOverflow.Ellipsis)
            s.unsandboxed?.let { Text(example.hq.spike.ui.helpers.HelperWords.unsandboxedBadge(example.hq.spike.ui.shell.rememberWords(), it), style = HqType.BodySm, color = Mts.DangerText, maxLines = 1, overflow = TextOverflow.Ellipsis) }
            Text(
                stringResource(R.string.sessions_stop_watching), style = HqType.BodySm, color = Mts.InkMuted,
                modifier = Modifier.heightIn(min = TouchTarget).clickable(enabled = !busy, role = Role.Button, onClick = { actions.onStopWatching(s.id) })
                    .semantics { contentDescription = stopLabel }.padding(top = 14.dp),
            )
        }
    }
}

internal fun statusWords(s: WatchedSession): Int = when {
    !s.running -> R.string.sessions_status_unknown
    s.needsAnswer -> R.string.sessions_status_blocked
    s.settle == "kept" -> R.string.helpers_settle_kept
    s.settle == "closing" -> R.string.helpers_settle_closing_soon
    s.settle == "done" -> R.string.helpers_settle_done
    s.agentStatus == "working" -> R.string.sessions_status_working
    s.agentStatus == "done" -> R.string.sessions_status_done
    s.agentStatus == "idle" -> R.string.sessions_status_idle
    else -> R.string.sessions_status_unknown
}
