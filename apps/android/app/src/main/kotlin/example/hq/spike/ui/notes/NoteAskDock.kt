package example.hq.spike.ui.notes

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import example.hq.spike.R
import example.hq.spike.ui.chat.AskReply
import example.hq.spike.ui.chat.NoteAskCard
import example.hq.spike.ui.chat.NoteAsks
import example.hq.spike.ui.chat.Spinner
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import example.hq.spike.ui.theme.HqKeyboard

private val Small = HqType.Caption.copy(fontSize = 13.sp, lineHeight = 18.sp)

/** What a note page needs to take a question and show its answer; the shell fills it from the chat. */
class NoteAskHooks(
    /** The latest question asked from each note, with its answer; a note page shows its own. */
    val cards: List<NoteAskCard> = emptyList(),
    /** The note's path and title, then the words. */
    val onAsk: (String, String, String) -> Unit = { _, _, _ -> },
    val onOpenChat: () -> Unit = {},
    /** The id of the chat message whose turn wrote a note; opens the chat at it. */
    val onOpenTurn: (String) -> Unit = {},
)

/**
 * The foot of a note page: the answer to the last question asked here (a card that says what was asked and quotes the reply, with Open in
 * chat), three short questions, and the Ask HQ field. The question goes to the chat thread in use with this note attached.
 */
@Composable
internal fun NoteAskDock(card: NoteAskCard?, onAsk: (String) -> Unit, onOpenChat: () -> Unit, collapsed: Boolean = false) {
    var draft by rememberSaveable { mutableStateOf("") }
    var focused by androidx.compose.runtime.remember { mutableStateOf(false) }
    val send = { val q = draft.trim(); if (q.isNotEmpty()) { onAsk(q); draft = "" } }
    // While the note is being read down the dock steps out of the way; a question being typed or answered keeps it where it is.
    val shown = !collapsed || card != null || draft.isNotBlank() || focused
    AnimatedVisibility(shown) {
    Column(Modifier.fillMaxWidth().background(Mts.Surface000).imePadding().padding(horizontal = 16.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (card != null) AskCard(card, onOpenChat)
        Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            for (chip in listOf(R.string.note_ask_summarize, R.string.note_ask_what_next, R.string.note_ask_draft_reply)) {
                val text = stringResource(chip)
                Box(Modifier.heightIn(min = 48.dp).clickable(role = Role.Button) { onAsk(text) }, contentAlignment = Alignment.Center) {
                    Text(text, style = HqType.BodySmBold, color = Mts.Ink, maxLines = 1, modifier = Modifier.clip(CircleShape).border(1.dp, Mts.Line, CircleShape).padding(horizontal = 14.dp, vertical = 8.dp))
                }
            }
        }
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            BasicTextField(
                value = draft, onValueChange = { draft = it },
                modifier = Modifier.weight(1f).heightIn(min = 48.dp).onFocusChanged { focused = it.isFocused }.clip(RoundedCornerShape(24.dp)).background(Mts.Surface100).padding(horizontal = 16.dp, vertical = 12.dp),
                textStyle = HqType.Body.copy(color = Mts.Ink), cursorBrush = SolidColor(Mts.BrandGreen), maxLines = 4,
                keyboardOptions = HqKeyboard.Sentences.copy(imeAction = ImeAction.Send), keyboardActions = KeyboardActions(onSend = { send() }),
                decorationBox = { inner ->
                    Box(contentAlignment = Alignment.CenterStart) {
                        if (draft.isEmpty()) Text(stringResource(R.string.vault_ask_about), style = HqType.Body, color = Mts.InkMuted, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        inner()
                    }
                },
            )
            val ready = draft.isNotBlank()
            Box(
                Modifier.size(48.dp).clip(CircleShape).background(if (ready) Mts.BrandGreen else Mts.Surface200).clickable(enabled = ready, role = Role.Button, onClick = send),
                contentAlignment = Alignment.Center,
            ) { Icon(HqIcons.Send, stringResource(R.string.chat_send), Modifier.size(22.dp), tint = if (ready) Mts.OnGreen else Mts.InkMuted) }
        }
    }
    }
}

/** What was asked from this page and what HQ said, with the way to the rest of it in the chat. */
@Composable
private fun AskCard(card: NoteAskCard, onOpenChat: () -> Unit) {
    val shape = RoundedCornerShape(12.dp)
    Column(Modifier.fillMaxWidth().clip(shape).background(Mts.Surface100).border(1.dp, Mts.Hairline, shape).padding(12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(stringResource(R.string.note_ask_you_asked), style = Small, color = Mts.InkMuted)
        Text(card.question, style = HqType.BodyBold, color = Mts.Ink, maxLines = 2, overflow = TextOverflow.Ellipsis)
        when (val r = card.reply) {
            AskReply.Waiting -> Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                Spinner(16)
                Text(stringResource(R.string.note_ask_waiting), style = HqType.BodySm, color = Mts.InkMuted)
            }
            AskReply.NotSent -> Text(stringResource(R.string.note_ask_failed), style = HqType.BodySm, color = Mts.InkMuted)
            is AskReply.Answered -> Text(NoteAsks.quote(r.text), style = HqType.BodySm, color = Mts.Ink, maxLines = 5, overflow = TextOverflow.Ellipsis)
        }
        Box(Modifier.heightIn(min = 48.dp).clickable(role = Role.Button, onClick = onOpenChat), contentAlignment = Alignment.CenterStart) {
            Text(stringResource(R.string.note_reply_open_chat), style = HqType.BodySmBold, color = Mts.BrandBlue)
        }
    }
}
