package example.hq.spike.ui.chat

import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.ui.chat.blocks.BlockActions
import example.hq.spike.ui.chat.blocks.RichText
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

/** A dashed outline, as the design draws a row of helper work (hq-ui.css `.wk`: 1 px dashed, 12 px corners). */
private fun Modifier.dashedBorder(color: Color, radius: Dp, width: Dp = 1.dp): Modifier = drawBehind {
    val w = width.toPx()
    val half = w / 2
    drawRoundRect(
        color, topLeft = Offset(half, half), size = Size(size.width - w, size.height - w), cornerRadius = CornerRadius(radius.toPx()),
        style = Stroke(width = w, pathEffect = PathEffect.dashPathEffect(floatArrayOf(6.dp.toPx(), 4.dp.toPx()))),
    )
}

/**
 * One row for everything a helper posted in a stretch (board T-Phone-Main): a spinner while it works, a check when it is done, the helper's
 * name, its latest line and how many updates there were. A tap lists the updates; it never opens by itself, and opening it does not move the reader.
 */
@Composable
fun WorkRowView(item: ChatItem.Work, info: WorkInfo, open: Boolean, onToggle: () -> Unit, blocks: BlockActions, modifier: Modifier = Modifier) {
    val title = info.name?.let { stringResource(R.string.work_row_title, it) } ?: stringResource(R.string.work_row_title_plain)
    val state = stringResource(if (info.running) R.string.work_row_running else R.string.work_row_finished)
    val count = remember(item.messages) { WorkRows.updateCount(item.messages) }
    val line = remember(item.messages) { WorkRows.latestLine(item.messages) }.ifBlank { state }
    val sub = pluralStringResource(R.plurals.work_row_sub, count, line, count)
    val shape = RoundedCornerShape(12.dp)
    val expanded = stringResource(if (open) R.string.inbox_update_expanded else R.string.inbox_update_collapsed)
    Column(modifier.fillMaxWidth()) {
        Row(
            Modifier.fillMaxWidth().heightIn(min = 52.dp).clip(shape).dashedBorder(Mts.Line, 12.dp)
                .clickable(role = Role.Button, onClick = onToggle).semantics { stateDescription = "$state. $expanded" }
                .padding(horizontal = 14.dp, vertical = 6.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
        ) {
            // The state is a word for a screen reader and a shape for the eye, never colour alone: a spinner runs, a check is done.
            if (info.running) Spinner(18) else Icon(HqIcons.Check, null, Modifier.size(18.dp), tint = Mts.BrandGreen)
            Column(Modifier.weight(1f)) {
                Text(title, style = HqType.BodySmBold, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(sub, style = HqType.BodySm, color = Mts.InkMuted, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            // When the latest of these came in.
            item.messages.lastOrNull()?.let { Text(ChatTime.clock(it.createdAt), style = HqType.Caption, color = Mts.InkMuted, maxLines = 1) }
            Icon(HqIcons.ChevronDown, null, Modifier.size(18.dp).rotate(if (open) 180f else 0f), tint = Mts.InkMuted)
        }
        if (open) {
            Column(Modifier.padding(start = 6.dp, top = 6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                item.messages.forEach { m ->
                    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        Text(ChatTime.clock(m.createdAt), style = HqType.Caption, color = Mts.InkMuted, modifier = Modifier.widthIn(min = 40.dp), maxLines = 1)
                        RichText(m.text.trim(), HqType.BodySm, Mts.InkMuted, blocks.onOpenNote, Modifier.weight(1f), blocks.onOpenId)
                    }
                }
            }
        }
    }
}
