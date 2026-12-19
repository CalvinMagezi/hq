package example.hq.spike.ui.inbox

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.ui.helpers.OutlineButton
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

/**
 * Approve all (low risk). When two or more plain approvals wait and HQ has marked each of them low risk (R0 or R1, nothing to read
 * first, nothing lost), one tap approves them together. HQ marks which cards qualify (`notice_words.batch`) and checks every id again
 * before approving it, so this list is only what to offer; an approval that loses something, comes after outside text or is R2 or
 * R3 keeps its own card and never appears here.
 */
object BatchApprove {
    /** The most cards one tap sends; HQ refuses more. */
    const val MAX = 25

    /** The cards to offer together: waiting approvals of the owner's that HQ marked batchable, oldest first, at most [MAX]. */
    fun pick(needs: List<InboxCard>): List<InboxCard> = needs
        .filter { it.kind == CardKind.Approval && it.dialog == null && it.canAllow && !it.silenced && !it.fromHelpers && !it.loses && it.readFirst == null && it.notice?.batch == true }
        .sortedBy { it.createdAt }
        .take(MAX)

    /** Whether the offer shows: at least two to approve together. One card has its own Allow. */
    fun offered(picked: List<InboxCard>): Boolean = picked.size >= 2

    /** One line of the list a tap away: what kind of ask, and its first fact. */
    fun line(card: InboxCard): String {
        val label = card.notice?.label ?: card.title
        val fact = card.summary.firstOrNull()?.value?.takeIf { it.isNotBlank() }
        return if (fact != null) "$label: $fact" else label
    }
}

/** The offer at the top of Needs you, and what the last tap did (kept a few seconds in [note] when fewer than two are left). */
@Composable
internal fun BatchApproveCard(picked: List<InboxCard>, busy: Boolean, offline: Boolean, note: String?, onApprove: () -> Unit) {
    val offer = BatchApprove.offered(picked)
    if (!offer && note == null) return
    var open by rememberSaveable { mutableStateOf(false) }
    val shape = RoundedCornerShape(16.dp)
    Column(
        Modifier.fillMaxWidth().clip(shape).background(Mts.Surface100).border(1.dp, Mts.Hairline, shape).padding(16.dp).testTag("batch-approve"),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            if (offer) pluralStringResource(R.plurals.batch_approve_waiting, picked.size, picked.size.toString()) else stringResource(R.string.batch_approve_title),
            style = HqType.BodyBold, color = Mts.Ink,
        )
        Text(note ?: stringResource(R.string.batch_approve_body), style = HqType.BodySm, color = Mts.InkMuted)
        if (offer) {
            OutlineButton(stringResource(R.string.batch_approve_show), Modifier.fillMaxWidth()) { open = !open }
            if (open) picked.forEach { Text(BatchApprove.line(it), style = HqType.BodySm, color = Mts.Ink, modifier = Modifier.testTag("batch-line")) }
            OutlineButton(stringResource(R.string.batch_approve_all, picked.size.toString()), Modifier.fillMaxWidth().testTag("batch-approve-all"), enabled = !busy && !offline, maxLines = Int.MAX_VALUE) { onApprove() }
        }
    }
}
