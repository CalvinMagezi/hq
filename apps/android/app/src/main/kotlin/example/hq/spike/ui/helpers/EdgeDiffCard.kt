package example.hq.spike.ui.helpers

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import example.hq.spike.R
import example.hq.spike.data.EdgeDiffFile
import example.hq.spike.data.EdgeDiffSummary
import example.hq.spike.ui.inbox.PrimaryButton
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

private val DiffMono = HqType.Caption.copy(fontFamily = FontFamily.Monospace, fontSize = 11.sp, lineHeight = 16.sp)
private const val LINE_TINT = 0.10f
private const val SCOPE_TINT = 0.15f
private val AddedBg = Mts.BrandGreen.copy(alpha = LINE_TINT)
private val RemovedBg = Mts.DangerText.copy(alpha = LINE_TINT)
private val OutOfScopeBg = Mts.Amber.copy(alpha = SCOPE_TINT)

/**
 * Compact native Compose diff card for an `hq-edge` session.
 *
 * Displays structured added/removed line counts, out-of-scope badges, and compact changed-line
 * previews so the owner can scan changes on a phone and tap into `pr_merge` approval or send a
 * follow-up.
 */
@Composable
fun EdgeDiffCard(
    summary: EdgeDiffSummary,
    prUrl: String?,
    branch: String?,
    onApproveMerge: () -> Unit,
    onFollowUp: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val cardShape = RoundedCornerShape(16.dp)
    Column(
        modifier = modifier
            .fillMaxWidth()
            .testTag("edge_diff_card")
            .clip(cardShape)
            .background(Mts.Surface100)
            .border(1.dp, Mts.Hairline, cardShape)
            .padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = stringResource(R.string.edge_diff_title),
                    style = HqType.BodyBold,
                    color = Mts.Ink,
                )
                if (!branch.isNullOrBlank()) {
                    Text(
                        text = branch,
                        style = DiffMono,
                        color = Mts.InkMuted,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            Row(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                if (!summary.isEmpty) {
                    Text(
                        text = pluralStringResource(
                            R.plurals.edge_diff_files_count,
                            summary.filesChanged,
                            summary.filesChanged.toString(),
                        ),
                        style = HqType.Caption,
                        color = Mts.InkMuted,
                    )
                }
                Text(
                    text = "+${summary.totalAdded}",
                    style = HqType.BodySmBold,
                    color = Mts.BrandGreen,
                    modifier = Modifier.testTag("edge_diff_total_added"),
                )
                Text(
                    text = "-${summary.totalRemoved}",
                    style = HqType.BodySmBold,
                    color = Mts.DangerText,
                    modifier = Modifier.testTag("edge_diff_total_removed"),
                )
            }
        }

        if (summary.hasOutOfScope) {
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("edge_diff_out_of_scope_banner")
                    .clip(RoundedCornerShape(10.dp))
                    .background(OutOfScopeBg)
                    .padding(horizontal = 10.dp, vertical = 8.dp),
            ) {
                Text(
                    text = stringResource(R.string.edge_diff_out_of_scope_banner),
                    style = HqType.Caption,
                    color = Mts.Amber,
                )
            }
        }

        if (summary.isEmpty) {
            Text(
                text = stringResource(R.string.edge_diff_empty),
                style = HqType.BodySm,
                color = Mts.InkMuted,
            )
        } else {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                summary.files.forEach { file ->
                    DiffFileRow(file)
                }
                val notListed = summary.filesChanged - summary.files.size
                if (notListed > 0) {
                    Text(stringResource(R.string.edge_diff_not_listed, notListed.toString()), style = HqType.Caption, color = Mts.InkMuted)
                }
            }
        }

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            if (!prUrl.isNullOrBlank()) {
                PrimaryButton(
                    label = stringResource(R.string.edge_diff_approve_merge),
                    modifier = Modifier.weight(1f).testTag("edge_diff_approve_merge"),
                    onClick = onApproveMerge,
                )
            }
            DiffOutlineButton(
                label = stringResource(R.string.edge_diff_follow_up),
                modifier = Modifier.weight(1f).testTag("edge_diff_follow_up"),
                onClick = onFollowUp,
            )
        }
    }
}

@Composable
private fun DiffFileRow(file: EdgeDiffFile) {
    val shape = RoundedCornerShape(10.dp)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(Mts.Surface000)
            .border(1.dp, if (file.outOfScope) Mts.Amber else Mts.Hairline, shape)
            .padding(10.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text(
                text = file.path,
                style = DiffMono,
                color = Mts.Ink,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            if (file.outOfScope) {
                Box(
                    modifier = Modifier
                        .testTag("edge_diff_out_of_scope_badge")
                        .clip(RoundedCornerShape(6.dp))
                        .background(OutOfScopeBg)
                        .padding(horizontal = 6.dp, vertical = 2.dp),
                ) {
                    Text(
                        text = stringResource(R.string.edge_diff_out_of_scope),
                        style = HqType.Caption,
                        color = Mts.Amber,
                    )
                }
            }
            if (file.uncounted) {
                Text(stringResource(R.string.edge_diff_uncounted), style = HqType.Caption, color = Mts.InkMuted)
            } else {
                Text(text = "+${file.added}", style = DiffMono, color = Mts.BrandGreen)
                Text(text = "-${file.removed}", style = DiffMono, color = Mts.DangerText)
            }
        }
        if (file.hunks.isNotEmpty()) {
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                file.hunks.forEach { line ->
                    val isAdded = line.startsWith("+")
                    val isRemoved = line.startsWith("-")
                    val bg = when {
                        isAdded -> AddedBg
                        isRemoved -> RemovedBg
                        else -> Color.Transparent
                    }
                    val fg = when {
                        isAdded -> Mts.BrandGreen
                        isRemoved -> Mts.DangerText
                        else -> Mts.InkMuted
                    }
                    Text(
                        text = line,
                        style = DiffMono,
                        color = fg,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(bg)
                            .padding(horizontal = 4.dp, vertical = 1.dp),
                    )
                }
            }
        }
    }
}

@Composable
private fun DiffOutlineButton(label: String, modifier: Modifier = Modifier, onClick: () -> Unit) {
    val shape = RoundedCornerShape(12.dp)
    Box(
        modifier = modifier
            .heightIn(min = 48.dp)
            .clip(shape)
            .border(1.dp, Mts.Line, shape)
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = 12.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(text = label, style = HqType.BodySmBold, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}
