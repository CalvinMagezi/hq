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
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.HqServices
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.Topic
import example.hq.spike.data.TopicCard
import example.hq.spike.data.TopicRef
import example.hq.spike.data.answerTopicCard
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import kotlinx.coroutines.launch

/** What goes on in a topic's chat, for the card that leads there. What waits for the owner says so first. */
enum class TopicNow(val words: Int) {
    NeedsYou(R.string.topic_card_needs_you), Working(R.string.topic_card_working), Answered(R.string.topic_card_answered);

    companion object {
        fun of(t: Topic?): TopicNow? = when {
            t == null -> null
            TopicListRules.needs(t) -> NeedsYou
            TopicListRules.running(t) -> Working
            TopicListRules.unread(t) -> Answered
            else -> null
        }
    }
}

private val CardShape = RoundedCornerShape(16.dp)
private val ButtonShape = RoundedCornerShape(20.dp)
private const val HTTP_CONFLICT = 409

/** The card as the owner's tap leaves it, until the saved reply comes back with the same answer in it. */
@Composable
fun TopicCardHost(messageId: String, index: Int, saved: TopicCard, now: (String) -> TopicNow?, onOpen: (TopicRef) -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var card by remember(messageId, index, saved) { mutableStateOf(saved) }
    var busy by remember(messageId, index) { mutableStateOf(false) }
    var said by remember(messageId, index) { mutableStateOf<Int?>(null) }

    fun answer(take: Boolean) {
        if (busy) return
        busy = true
        said = null
        scope.launch {
            try {
                val topic = HqServices.get(context).client.answerTopicCard(messageId, index, take)
                card = card.copy(topic = topic ?: card.topic, answer = if (take) TopicCard.Answer.Taken else TopicCard.Answer.Declined)
                if (topic != null) onOpen(topic)
            } catch (e: HqUnavailable) {
                said = if (e.status == HTTP_CONFLICT && e.serverMessage == "answered_already") R.string.topic_card_done_elsewhere else R.string.topic_card_failed
            } finally {
                busy = false
            }
        }
    }
    TopicCardView(card, card.topic?.let { now(it.id) }, busy, said, onOpen, ::answer)
}

/** Work passed to a topic, with what goes on there and the way in; or an offer to, with the exact words a tap sends. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun TopicCardView(card: TopicCard, now: TopicNow?, busy: Boolean, said: Int?, onOpen: (TopicRef) -> Unit, onAnswer: (Boolean) -> Unit) {
    // Turned down: it leaves the reply as if it had not been offered.
    if (card.answer == TopicCard.Answer.Declined) return
    val waits = card.offer && card.answer == null
    val title = when {
        !waits -> R.string.topic_card_sent
        card.topic != null -> R.string.topic_card_offer
        else -> R.string.topic_card_offer_new
    }
    Column(
        Modifier.padding(top = 12.dp).fillMaxWidth().clip(CardShape).background(Mts.Surface200).border(1.dp, Mts.Hairline, CardShape).padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(HqIcons.Topic, null, Modifier.size(18.dp), tint = Mts.InkMuted)
            Text(stringResource(title, card.name), style = HqType.BodyBold, color = Mts.Ink)
        }
        var whole by remember(card.prompt) { mutableStateOf(false) }
        Text(
            card.prompt, style = HqType.BodySm, color = Mts.InkMuted, maxLines = if (whole) Int.MAX_VALUE else if (waits) OFFER_LINES else SENT_LINES, overflow = TextOverflow.Ellipsis,
            modifier = Modifier.clickable(role = Role.Button) { whole = !whole },
        )
        if (!waits && now != null) Text(stringResource(now.words), style = HqType.BodySm, color = if (now == TopicNow.NeedsYou) Mts.Amber else Mts.Ink)
        if (said != null) Text(stringResource(said), style = HqType.BodySm, color = Mts.Ink, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite })
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            if (waits) {
                CardButton(stringResource(R.string.topic_card_send), filled = true, enabled = !busy) { onAnswer(true) }
                CardButton(stringResource(R.string.topic_card_not_now), filled = false, enabled = !busy) { onAnswer(false) }
            } else card.topic?.let { TopicOpenButton(it, onOpen) }
        }
    }
}

/** "Open Website": into the topic's own chat. */
@Composable
fun TopicOpenButton(topic: TopicRef, onOpen: (TopicRef) -> Unit, modifier: Modifier = Modifier) =
    CardButton(stringResource(R.string.topic_card_open, topic.name), filled = true, enabled = true, modifier = modifier) { onOpen(topic) }

@Composable
private fun CardButton(text: String, filled: Boolean, enabled: Boolean, modifier: Modifier = Modifier, onClick: () -> Unit) {
    Row(
        modifier.heightIn(min = 48.dp).clip(ButtonShape).background(if (filled) Mts.Surface100 else Mts.Surface200).border(1.dp, Mts.Line, ButtonShape)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick).padding(horizontal = 16.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) { Text(text, style = if (filled) HqType.BodySmBold else HqType.BodySm, color = if (enabled) Mts.Ink else Mts.InkMuted, maxLines = 1, overflow = TextOverflow.Ellipsis) }
}

private const val OFFER_LINES = 8
private const val SENT_LINES = 2
