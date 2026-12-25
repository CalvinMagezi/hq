package example.hq.spike.ui.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.StreamMark
import example.hq.spike.data.StreamStatus
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

/** What a job's state is called on its card and its bar. */
internal fun streamWords(status: StreamStatus): Int = when (status) {
    StreamStatus.Running -> R.string.stream_working
    StreamStatus.Waiting -> R.string.stream_waiting
    StreamStatus.Done -> R.string.stream_done
    StreamStatus.Failed -> R.string.stream_failed
    StreamStatus.Stopped -> R.string.stream_stopped
}

/** Under the message that started a job beside the chat: where it has got to, a way in, and a stop while it runs. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun StreamCard(mark: StreamMark, onOpen: (StreamMark) -> Unit, onStop: (String) -> Unit, modifier: Modifier = Modifier) {
    val shape = RoundedCornerShape(16.dp)
    // Wraps when large text leaves no room for the state and both buttons on one line.
    FlowRow(
        modifier.padding(top = 4.dp).clip(shape).background(Mts.Surface100).border(1.dp, Mts.Line, shape).padding(start = 12.dp, end = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp), itemVerticalAlignment = Alignment.CenterVertically,
    ) {
        Row(Modifier.heightIn(min = 48.dp).padding(end = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            if (mark.status == StreamStatus.Running) CircularProgressIndicator(Modifier.size(14.dp), color = Mts.InkMuted, strokeWidth = 2.dp)
            Text(stringResource(streamWords(mark.status)), style = HqType.BodySm, color = Mts.InkMuted)
        }
        if (mark.status == StreamStatus.Running) CardAction(stringResource(R.string.chat_stop), Mts.Ink) { onStop(mark.threadId) }
        val named = stringResource(R.string.stream_open_named, mark.title)
        CardAction(stringResource(R.string.stream_open), Mts.BrandBlue, Modifier.semantics { contentDescription = named }) { onOpen(mark) }
    }
}

@Composable
private fun CardAction(label: String, color: androidx.compose.ui.graphics.Color, modifier: Modifier = Modifier, onClick: () -> Unit) {
    Box(
        modifier.heightIn(min = 48.dp).clip(RoundedCornerShape(12.dp)).clickable(role = Role.Button, onClick = onClick).padding(horizontal = 8.dp),
        contentAlignment = Alignment.Center,
    ) { Text(label, style = HqType.BodySmBold, color = color) }
}

/** Over the answer that came back: which job it is from, and the way to how it was done. */
@Composable
fun StreamFrom(mark: StreamMark, onOpen: (StreamMark) -> Unit) {
    Box(
        Modifier.heightIn(min = 48.dp).clip(RoundedCornerShape(12.dp)).clickable(role = Role.Button) { onOpen(mark) }.padding(horizontal = 4.dp),
        contentAlignment = Alignment.CenterStart,
    ) { Text(stringResource(R.string.stream_from, mark.title), style = HqType.BodySmBold, color = Mts.BrandBlue, maxLines = 1, overflow = TextOverflow.Ellipsis) }
}

/** The top of a job's own chat: its name, where it has got to, and the way back. */
@Composable
fun StreamBar(mark: StreamMark, onBack: () -> Unit) {
    Row(Modifier.fillMaxWidth().padding(start = 4.dp, end = 16.dp), horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
        IconButton(onBack, Modifier.size(48.dp)) { Icon(HqIcons.ArrowBack, stringResource(R.string.chat_back_to_main), Modifier.size(24.dp), tint = Mts.Ink) }
        Text(mark.title, style = HqType.BodyBold, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f).semantics { heading() })
        Text(stringResource(streamWords(mark.status)), style = HqType.Caption, color = Mts.InkMuted)
    }
}

/** Over the box while HQ is replying: what Send will do with these words, and the other choice. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun BesideLine(beside: Boolean, onBeside: (Boolean) -> Unit) {
    FlowRow(Modifier.fillMaxWidth().padding(horizontal = 12.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), itemVerticalAlignment = Alignment.CenterVertically) {
        Text(stringResource(if (beside) R.string.stream_beside_note else R.string.stream_add_note), style = HqType.Caption, color = Mts.InkMuted)
        CardAction(stringResource(if (beside) R.string.stream_beside_add else R.string.stream_add_new), Mts.BrandBlue) { onBeside(!beside) }
    }
}
