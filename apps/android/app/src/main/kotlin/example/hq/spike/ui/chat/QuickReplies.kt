package example.hq.spike.ui.chat

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.Instants
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

/**
 * The answers a question card offers as buttons. HQ chooses them where the question is written
 * (`meta.quick_replies`); a tap sends exactly that text as the reply to the card, and the card then shows what was said.
 */
object QuickReplies {
    /** A card's buttons stop being offered after this long: by then the situation has moved on. */
    const val MAX_AGE_MS = 24L * 60 * 60 * 1000

    sealed interface State {
        data class Open(val options: List<String>) : State
        data class Answered(val text: String) : State
    }

    /**
     * Worked out from the messages themselves, so every device agrees: a card is answered when a later message of the owner
     * replies to it, whether by a tap or by typing.
     */
    fun stateOf(messages: List<UiMessage>, card: UiMessage, nowMs: Long = System.currentTimeMillis()): State? {
        if (card.speaker != Speaker.Reply || card.quickReplies.isEmpty() || card.id.startsWith("local-")) return null
        messages.firstOrNull { it.speaker == Speaker.User && it.replyTo == card.id }?.let { return State.Answered(it.text) }
        val at = Instants.parse(card.createdAt)?.toEpochMilli() ?: return null
        return if (nowMs - at > MAX_AGE_MS) null else State.Open(card.quickReplies)
    }

    /** True while the newest message is a question card whose buttons are still waiting for an answer. */
    fun asking(messages: List<UiMessage>, nowMs: Long = System.currentTimeMillis()): Boolean {
        val last = messages.lastOrNull() ?: return false
        return stateOf(messages, last, nowMs) is State.Open
    }
}

private val ButtonShape = RoundedCornerShape(20.dp)

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun QuickReplyRow(state: QuickReplies.State, onPick: (String) -> Unit, onOther: () -> Unit, modifier: Modifier = Modifier) {
    when (state) {
        is QuickReplies.State.Answered -> Row(modifier.padding(top = 8.dp), horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(HqIcons.Check, null, Modifier.size(16.dp), tint = Mts.BrandGreen)
            Text(stringResource(R.string.chat_quick_answered, state.text), style = HqType.Caption, color = Mts.InkMuted)
        }
        is QuickReplies.State.Open -> FlowRow(
            modifier.fillMaxWidth().padding(top = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            state.options.forEach { text -> QuickButton(text, filled = true) { onPick(text) } }
            QuickButton(stringResource(R.string.chat_quick_other), filled = false, onClick = onOther)
        }
    }
}

@Composable
private fun QuickButton(text: String, filled: Boolean, onClick: () -> Unit) {
    Row(
        Modifier.heightIn(min = 48.dp).clip(ButtonShape).background(if (filled) Mts.Surface200 else Mts.Surface100)
            .border(1.dp, Mts.Line, ButtonShape).clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = 14.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(text, style = if (filled) HqType.BodySmBold else HqType.BodySm, color = Mts.Ink)
    }
}
