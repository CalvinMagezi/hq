package example.hq.spike.ui.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.ui.shell.AttentionGate
import example.hq.spike.ui.shell.AttentionKind
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

private val BriefShape = RoundedCornerShape(16.dp)

/** What the card's taps do; the model holds the state and the calls. */
data class BriefActions(
    val onToggle: () -> Unit = {},
    val onFold: () -> Unit = {},
    val onGotIt: () -> Unit = {},
    val onSnooze: () -> Unit = {},
    val onSkip: () -> Unit = {},
    val onStart: (List<String>) -> Unit = {},
    val onChoose: (String, String) -> Unit = { _, _ -> },
    val onUndo: () -> Unit = {},
    val onRowAct: (String) -> Unit = {},
)

private fun sectionTitle(section: String): Int = when (section) {
    "needs_you" -> R.string.brief_section_needs_you
    "due" -> R.string.brief_section_due
    "meetings" -> R.string.brief_section_meetings
    "helpers" -> R.string.brief_section_helpers
    "done" -> R.string.brief_section_done
    "stuck" -> R.string.brief_section_stuck
    "lanes" -> R.string.brief_section_lanes
    "carry" -> R.string.brief_section_carry
    "topic" -> R.string.brief_section_topic
    "ci" -> R.string.brief_section_ci
    "allowance" -> R.string.brief_section_allowance
    "unclaimed" -> R.string.brief_section_unclaimed
    "open" -> R.string.brief_section_open
    else -> R.string.brief_section_tonight
}

private fun slotTitle(slot: String): Int = when (slot) {
    "morning" -> R.string.brief_slot_morning
    "midday" -> R.string.brief_slot_midday
    else -> R.string.brief_slot_evening
}

private fun receiptWords(what: BriefReceipt): Int = when (what) {
    BriefReceipt.Acked -> R.string.brief_receipt_acked
    BriefReceipt.Snoozed -> R.string.brief_receipt_snoozed
    BriefReceipt.Skipped -> R.string.brief_receipt_skipped
    BriefReceipt.Started -> R.string.brief_receipt_started
    BriefReceipt.Tomorrow -> R.string.brief_receipt_tomorrow
    BriefReceipt.Dismissed -> R.string.brief_receipt_dismissed
    BriefReceipt.Parked -> R.string.brief_receipt_parked
}

/**
 * The morning, midday or evening brief in the one slot above the composer: only its headline folded, the facts line and one big button closed, every
 * section with a tap per row open. After a tap it becomes one line, with Undo when the tap can be undone.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun BriefSlot(state: ChatUiState, actions: BriefActions) {
    val receipt = state.briefReceipt
    if (receipt != null) {
        AttentionGate(AttentionKind.Offer, "brief-receipt-" + receipt.id) {
            Row(
                Modifier.padding(horizontal = 16.dp, vertical = 8.dp).fillMaxWidth().semantics { liveRegion = LiveRegionMode.Polite },
                horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(stringResource(receiptWords(receipt.what)), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.weight(1f))
                if (Briefs.canUndo(receipt.what)) BriefButton(stringResource(R.string.brief_undo), Mts.Surface200, Mts.Ink, Modifier, actions.onUndo)
            }
        }
        return
    }
    val brief = state.brief ?: return
    val startIds = Briefs.startIds(brief)
    AttentionGate(AttentionKind.Offer, "brief-" + brief.id) {
        Column(
            Modifier.padding(horizontal = 16.dp, vertical = 8.dp).fillMaxWidth().clip(BriefShape).background(Mts.Surface100)
                .border(1.dp, Mts.Hairline, BriefShape).padding(start = 16.dp, end = 16.dp, bottom = if (state.briefFolded) 0.dp else 16.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            BriefFoldRow(brief, state.briefFolded, actions.onFold)
            if (state.briefFolded) {
                BriefProblem(state)
                return@Column
            }
            Text(brief.headline, style = HqType.BodySmBold, color = Mts.Ink, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite })
            if (!state.briefOpen) {
                brief.groups.flatMap { it.rows }.take(Briefs.CLOSED_ROWS).forEach { Text(it.text, style = HqType.BodySm, color = Mts.Ink) }
            } else {
                brief.groups.forEach { g ->
                    Text(stringResource(sectionTitle(g.section)), style = HqType.BodySmBold, color = Mts.InkMuted)
                    g.rows.forEach { r ->
                        Text(r.text, style = HqType.BodySm, color = Mts.Ink)
                        val task = r.start
                        val act = r.act
                        if (act != null) {
                            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                BriefButton(stringResource(R.string.brief_park_all), Mts.Surface200, Mts.Ink, Modifier) { actions.onRowAct(act) }
                            }
                        }
                        if (task != null) {
                            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                BriefButton(stringResource(R.string.brief_start_row), Mts.BrandGreen, Mts.OnGreen, Modifier) { actions.onStart(listOf(task)) }
                                BriefButton(stringResource(R.string.brief_tomorrow), Mts.Surface200, Mts.Ink, Modifier) { actions.onChoose(task, "defer") }
                                BriefButton(stringResource(R.string.brief_not_this), Mts.Surface200, Mts.Ink, Modifier) { actions.onChoose(task, "dismiss") }
                            }
                        }
                    }
                }
            }
            BriefProblem(state)
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Briefs.foot(state.briefOpen, startIds.isNotEmpty()).forEach { f ->
                    when (f) {
                        Briefs.Foot.Start -> BriefButton(pluralStringResource(R.plurals.brief_start, startIds.size, startIds.size), Mts.BrandGreen, Mts.OnGreen, Modifier) { actions.onStart(startIds) }
                        Briefs.Foot.GotIt -> BriefButton(
                            stringResource(R.string.brief_got_it), if (startIds.isEmpty()) Mts.BrandGreen else Mts.Surface200,
                            if (startIds.isEmpty()) Mts.OnGreen else Mts.Ink, Modifier, actions.onGotIt,
                        )
                        Briefs.Foot.Details -> BriefButton(
                            stringResource(if (state.briefOpen) R.string.brief_hide_details else R.string.brief_details), Mts.Surface200, Mts.Ink, Modifier, actions.onToggle,
                        )
                        Briefs.Foot.Snooze -> BriefButton(stringResource(R.string.brief_snooze), Mts.Surface200, Mts.Ink, Modifier, actions.onSnooze)
                        Briefs.Foot.Skip -> BriefButton(stringResource(R.string.brief_skip), Mts.Surface200, Mts.Ink, Modifier, actions.onSkip)
                    }
                }
            }
        }
    }
}

/** The top of the card, one tap wide: the headline when folded, the slot's name when not. */
@Composable
private fun BriefFoldRow(brief: Brief, folded: Boolean, onFold: () -> Unit) {
    val does = stringResource(if (folded) R.string.brief_unfold else R.string.brief_fold)
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(onClickLabel = does, role = Role.Button, onClick = onFold),
        horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            if (folded) brief.headline else stringResource(slotTitle(brief.slot)),
            style = if (folded) HqType.BodySmBold else HqType.BodySm, color = if (folded) Mts.Ink else Mts.InkMuted,
            maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f),
        )
        Icon(if (folded) HqIcons.ChevronDown else HqIcons.ChevronUp, null, Modifier.size(20.dp), tint = Mts.InkMuted)
    }
}

@Composable
private fun BriefProblem(state: ChatUiState) {
    val problem = state.briefRefused ?: if (state.briefFailed) stringResource(R.string.brief_failed) else return
    Text(problem, style = HqType.BodySm, color = Mts.DangerText, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite })
}

@Composable
private fun BriefButton(label: String, fill: Color, ink: Color, modifier: Modifier, onClick: () -> Unit) {
    Row(
        modifier.heightIn(min = 48.dp).clip(CircleShape).background(fill).border(1.dp, Mts.Hairline, CircleShape)
            .clickable(role = Role.Button, onClick = onClick).padding(horizontal = 20.dp).semantics { contentDescription = label },
        horizontalArrangement = Arrangement.Center, verticalAlignment = Alignment.CenterVertically,
    ) { Text(label, style = HqType.BodySmBold, color = ink) }
}
