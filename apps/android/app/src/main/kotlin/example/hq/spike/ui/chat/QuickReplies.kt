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
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.Instants
import example.hq.spike.data.QuickKind
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

/**
 * What a reply offers as buttons. HQ chooses them where the reply is written (`meta.quick_replies`); a tap sends exactly that text.
 * A question then shows what was answered, a list of steps ticks off the one that was tapped, and a guess at what comes next is gone.
 */
object QuickReplies {
    /** A card's buttons stop being offered after this long: by then the situation has moved on. */
    const val MAX_AGE_MS = 24L * 60 * 60 * 1000

    sealed interface State {
        /** [done]: steps already tapped. [next]: only a guess at what the owner may say, so the box beside it is the "something else". */
        data class Open(val options: List<String>, val done: List<String> = emptyList(), val next: Boolean = false) : State
        data class Answered(val text: String) : State
    }

    /**
     * Worked out from the messages themselves, so every device agrees: a card is answered when a later message of the owner
     * replies to it, whether by a tap or by typing, and a step is done when the owner has sent its words since.
     */
    fun stateOf(messages: List<UiMessage>, card: UiMessage, nowMs: Long = System.currentTimeMillis()): State? {
        if (card.speaker != Speaker.Reply || card.quickReplies.isEmpty() || card.id.startsWith("local-")) return null
        if (card.quickKind == QuickKind.Ask) {
            messages.firstOrNull { it.speaker == Speaker.User && it.replyTo == card.id }?.let { return State.Answered(it.text) }
            return if (isOld(card, nowMs)) null else State.Open(card.quickReplies)
        }
        val since = messages.drop(messages.indexOfFirst { it.id == card.id } + 1).filter { it.speaker == Speaker.User }
        if (card.quickKind == QuickKind.Next) return if (since.isNotEmpty() || isOld(card, nowMs)) null else State.Open(card.quickReplies, next = true)
        // A step tapped while HQ was busy waited in line, and what waits in line cannot carry the card it answers.
        val sent = since.filter { it.replyTo == null || it.replyTo == card.id }.map { it.text.trim() }.toSet()
        val (done, open) = card.quickReplies.partition { it in sent }
        val options = if (isOld(card, nowMs)) emptyList() else open
        return if (options.isEmpty() && done.isEmpty()) null else State.Open(options, done)
    }

    private fun isOld(card: UiMessage, nowMs: Long): Boolean {
        val at = Instants.parse(card.createdAt)?.toEpochMilli() ?: return true
        return nowMs - at > MAX_AGE_MS
    }

    /** True while the newest message is a card whose buttons wait for the owner; a guess at what they may say next waits for nothing. */
    fun asking(messages: List<UiMessage>, nowMs: Long = System.currentTimeMillis()): Boolean {
        val last = messages.lastOrNull() ?: return false
        return (stateOf(messages, last, nowMs) as? State.Open)?.let { !it.next && it.options.isNotEmpty() } == true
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
            state.done.forEach { text -> SentStep(text) }
            state.options.forEach { text -> QuickButton(text, filled = true) { onPick(text) } }
            if (!state.next && state.options.isNotEmpty()) QuickButton(stringResource(R.string.chat_quick_other), filled = false, onClick = onOther)
        }
    }
}

/** A step the owner already tapped: ticked, and no longer a button. */
@Composable
private fun SentStep(text: String) {
    val spoken = stringResource(R.string.chat_quick_sent, text)
    Row(
        Modifier.heightIn(min = 48.dp).padding(end = 6.dp).clearAndSetSemantics { contentDescription = spoken },
        horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(HqIcons.Check, null, Modifier.size(16.dp), tint = Mts.BrandGreen)
        Text(text, style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.weight(1f, fill = false))
    }
}

@Composable
internal fun QuickButton(text: String, filled: Boolean, onClick: () -> Unit) {
    Row(
        Modifier.heightIn(min = 48.dp).clip(ButtonShape).background(if (filled) Mts.Surface200 else Mts.Surface100)
            .border(1.dp, Mts.Line, ButtonShape).clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = 14.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(text, style = if (filled) HqType.BodySmBold else HqType.BodySm, color = Mts.Ink)
    }
}
