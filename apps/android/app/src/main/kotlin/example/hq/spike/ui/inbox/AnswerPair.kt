package example.hq.spike.ui.inbox

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.ui.helpers.OutlineButton

/**
 * The two answers to a request, the same wherever one is asked: Decline first, then the yes. Side by side and equally wide, or one
 * per line at a large text size, where the words wrap and are never cut. [losing] makes the yes red; [sending] shows it on its way.
 */
@Composable
internal fun AnswerPair(allow: String, enabled: Boolean, sending: Boolean, losing: Boolean = false, onDecline: () -> Unit, onAllow: () -> Unit) {
    val yes = if (sending) stringResource(R.string.approval_answering) else allow
    val no = stringResource(R.string.inbox_decline)
    if (AnswerLayout.stacked(LocalDensity.current.fontScale)) {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlineButton(no, Modifier.fillMaxWidth(), enabled = enabled, maxLines = Int.MAX_VALUE, onClick = onDecline)
            Yes(yes, Modifier.fillMaxWidth(), enabled, sending, losing, Int.MAX_VALUE, onAllow)
        }
    } else {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            OutlineButton(no, Modifier.weight(1f), enabled = enabled, onClick = onDecline)
            Yes(yes, Modifier.weight(1f), enabled, sending, losing, 1, onAllow)
        }
    }
}

@Composable
private fun Yes(label: String, modifier: Modifier, enabled: Boolean, sending: Boolean, losing: Boolean, maxLines: Int, onClick: () -> Unit) {
    if (losing) DangerButton(label, modifier, enabled, maxLines, sending, onClick) else PrimaryButton(label, modifier, enabled, maxLines, sending, onClick)
}
