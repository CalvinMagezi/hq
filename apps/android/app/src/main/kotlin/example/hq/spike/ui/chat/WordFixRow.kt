package example.hq.spike.ui.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.input.OffsetMapping
import androidx.compose.ui.text.input.TransformedText
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import online.agenthq.lexicon.WordFix

/** Marks the words that may have been misheard, so the owner sees which the offers below are about. */
fun underlineFixes(fixes: List<WordFix>): VisualTransformation = VisualTransformation { text ->
    val marked = buildAnnotatedString {
        append(text)
        fixes.forEach { fix -> fix.placeIn(text.text)?.let { addStyle(SpanStyle(textDecoration = TextDecoration.Underline), it.start, it.end) } }
    }
    TransformedText(marked, OffsetMapping.Identity)
}

/** What may have been said instead, one chip each: a tap changes the word, the x keeps it and the offer is not made again. */
@Composable
fun WordFixRow(fixes: List<WordFix>, onAccept: (WordFix, String) -> Unit, onReject: (WordFix, String) -> Unit, modifier: Modifier = Modifier) {
    Row(modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        fixes.forEach { fix ->
            fix.options.forEach { option ->
                val change = stringResource(R.string.speech_word_fix_change, fix.heard, option)
                val keep = stringResource(R.string.speech_word_fix_keep, fix.heard)
                Row(
                    Modifier.heightIn(min = 48.dp).clip(CircleShape).background(Mts.Surface200).border(1.dp, Mts.Hairline, CircleShape),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Box(
                        Modifier.heightIn(min = 48.dp).clickable(role = Role.Button, onClickLabel = change) { onAccept(fix, option) }.semantics { contentDescription = change }.padding(start = 16.dp, end = 4.dp),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(stringResource(R.string.speech_word_fix, fix.heard, option), style = HqType.ToolLine, color = Mts.Ink, maxLines = 1)
                    }
                    Box(Modifier.size(48.dp).clickable(role = Role.Button, onClickLabel = keep) { onReject(fix, option) }.semantics { contentDescription = keep }, contentAlignment = Alignment.Center) {
                        Icon(HqIcons.Close, null, Modifier.size(16.dp), tint = Mts.Ink)
                    }
                }
            }
        }
    }
}

/** The offers that are left once [option] has been turned down for [fix]. */
fun List<WordFix>.without(fix: WordFix, option: String): List<WordFix> =
    map { if (it == fix) it.copy(options = it.options - option) else it }.filter { it.options.isNotEmpty() }
