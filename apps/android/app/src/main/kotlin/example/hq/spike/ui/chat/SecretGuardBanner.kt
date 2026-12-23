package example.hq.spike.ui.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

/** Shown while the draft holds something shaped like a key: ask HQ for a secret card instead, edit, or send anyway. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun SecretGuardBanner(draft: String, found: SecretGuard.Finding, onDraft: (String) -> Unit, onSendAnyway: () -> Unit) {
    val removed = stringResource(R.string.secret_guard_removed)
    val request = stringResource(R.string.secret_guard_card_request)
    Column(Modifier.padding(horizontal = 16.dp).semantics { liveRegion = LiveRegionMode.Polite }, verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text(stringResource(R.string.secret_guard_warning), style = HqType.Caption, color = Mts.DangerText)
        // Two lines when they do not fit beside each other: a choice cut at the edge reads as one that is not there.
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            GuardAction(stringResource(R.string.secret_guard_use_card)) { onDraft(SecretGuard.withCardRequest(draft, removed, request)) }
            GuardAction(stringResource(R.string.secret_guard_send_anyway), onClick = onSendAnyway)
        }
    }
}

@Composable
private fun GuardAction(label: String, onClick: () -> Unit) {
    Box(
        Modifier.heightIn(min = 48.dp).clip(CircleShape).background(Mts.Surface200).border(1.dp, Mts.Hairline, CircleShape)
            .clickable(role = Role.Button, onClickLabel = label, onClick = onClick).padding(horizontal = 16.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(label, style = HqType.ToolLine, color = Mts.Ink, maxLines = 1)
    }
}
