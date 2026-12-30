package online.agenthq.keys

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.sp

internal class ClipActions(
    val paste: (Clip) -> Unit,
    val pin: (Clip) -> Unit,
    val remove: (Clip) -> Unit,
    val clear: () -> Unit,
    val close: () -> Unit,
)

/** The list of copies, shown in place of the keys and as tall as them. */
@Composable
internal fun ClipboardPanel(clips: List<Clip>, height: Dp, actions: ClipActions) {
    Column(Modifier.fillMaxWidth().wrapContentWidth(Alignment.CenterHorizontally).widthIn(max = Tokens.ReadingWidth).height(height)) {
        // The words here start and end where the words in the cards below do.
        Row(Modifier.fillMaxWidth().padding(start = Tokens.Inset + Tokens.KeyInset - Tokens.Gap, end = Tokens.KeyInset), verticalAlignment = Alignment.CenterVertically) {
            Action(stringResource(R.string.back_to_keys), Tokens.Ink, actions.close)
            BasicText(
                stringResource(R.string.clip_note),
                modifier = Modifier.weight(1f).padding(horizontal = Tokens.Gap),
                style = TextStyle(color = Tokens.Muted, fontSize = 12.sp),
            )
            if (clips.any { !it.pinned }) Action(stringResource(R.string.clip_clear), Tokens.Ink, actions.clear)
        }
        Column(Modifier.fillMaxWidth().weight(1f).verticalScroll(rememberScrollState())) {
            if (clips.isEmpty()) {
                BasicText(
                    stringResource(R.string.clip_empty),
                    modifier = Modifier.padding(horizontal = Tokens.Inset + Tokens.KeyInset, vertical = Tokens.Inset),
                    style = TextStyle(color = Tokens.Muted, fontSize = 16.sp),
                )
            }
            for (clip in clips) {
                Row(
                    Modifier.fillMaxWidth().padding(Tokens.KeyInset).clip(RoundedCornerShape(Tokens.SmallRadius)).background(Tokens.Panel),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Box(
                        Modifier.weight(1f).heightIn(min = Tokens.KeyHeight)
                            .clickable(role = Role.Button) { actions.paste(clip) }.padding(Tokens.Inset),
                        contentAlignment = Alignment.CenterStart,
                    ) {
                        BasicText(
                            onOneLine(clip.text, 200),
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                            style = TextStyle(color = Tokens.Ink, fontSize = 16.sp),
                        )
                    }
                    Action(
                        stringResource(if (clip.pinned) R.string.clip_unpin else R.string.clip_pin),
                        if (clip.pinned) Tokens.BrandGreen else Tokens.Muted,
                    ) { actions.pin(clip) }
                    Action(stringResource(R.string.clip_remove), Tokens.Muted) { actions.remove(clip) }
                }
            }
        }
    }
}

/** The start of [text] as one line: a note's blank lines and indents would otherwise show as gaps. */
internal fun onOneLine(text: String, most: Int): String = text.take(most * 2).trim().replace(SPACES, " ").take(most)

private val SPACES = Regex("""\s+""")

@Composable
private fun Action(label: String, color: Color, onClick: () -> Unit) {
    Box(
        Modifier.heightIn(min = Tokens.TouchTarget).widthIn(min = Tokens.TouchTarget)
            .clip(RoundedCornerShape(Tokens.SmallRadius))
            .clickable(role = Role.Button, onClick = onClick).padding(horizontal = Tokens.Gap),
        contentAlignment = Alignment.Center,
    ) {
        BasicText(label, style = TextStyle(color = color, fontSize = 15.sp), maxLines = 1)
    }
}
