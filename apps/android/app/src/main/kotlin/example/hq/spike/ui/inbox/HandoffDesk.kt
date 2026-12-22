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
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.StagedHandoff
import example.hq.spike.ui.helpers.OutlineButton
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

/**
 * "File all" for finished work, the same offer the web Inbox makes: new notes from work that read nothing outside can be
 * filed with one tap. HQ applies the rule again for each one, so this only counts what to offer.
 */
object HandoffDesk {
    /** The inbox source of a finished piece of work (`hq_core::handoff::SOURCE`). */
    const val SOURCE = "handoff"

    /** One piece has its own Approve. */
    const val MIN = 2

    fun safeCount(staged: List<StagedHandoff>, needs: List<InboxCard>): Int {
        val shown = needs.map { it.id }.toSet()
        return staged.count { it.itemId in shown && !it.tainted && !it.replaces && it.kind != "email" }
    }
}

@Composable
internal fun HandoffDeskCard(safe: Int, busy: Boolean, offline: Boolean, note: String?, onFile: () -> Unit) {
    val offer = safe >= HandoffDesk.MIN && note == null
    if (!offer && note == null) return
    val shape = RoundedCornerShape(16.dp)
    Column(
        Modifier.fillMaxWidth().clip(shape).background(Mts.Surface100).border(1.dp, Mts.Hairline, shape).padding(16.dp).testTag("handoff-desk"),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            if (offer) pluralStringResource(R.plurals.handoff_desk_waiting, safe, safe.toString()) else stringResource(R.string.handoff_desk_title),
            style = HqType.BodyBold, color = Mts.Ink,
        )
        Text(note ?: stringResource(R.string.handoff_desk_body), style = HqType.BodySm, color = Mts.InkMuted)
        if (offer) OutlineButton(stringResource(R.string.handoff_desk_file_all, safe.toString()), Modifier.fillMaxWidth().testTag("handoff-file-all"), enabled = !busy && !offline, maxLines = Int.MAX_VALUE) { onFile() }
    }
}
