package example.hq.spike.ui.inbox

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import example.hq.spike.R
import example.hq.spike.data.AskFacts
import example.hq.spike.data.AskOption
import example.hq.spike.data.AskQuestion
import example.hq.spike.ui.theme.HqKeyboard
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter

private val Small = HqType.Caption.copy(fontSize = 13.sp, lineHeight = 18.sp)

/** The number to type into an authenticator: read across a desk, so much larger than anything else on the card. */
private val SignInNumber = HqType.Caption.copy(fontSize = 56.sp, lineHeight = 64.sp)

/** The string for the risk tier HQ worked out for an ask: the same plain words a notice uses. */
internal fun askTierRes(tier: String): Int = when (tier) {
    "R0" -> R.string.notice_tier_r0
    "R1" -> R.string.notice_tier_r1
    "R3" -> R.string.notice_tier_r3
    else -> R.string.notice_tier_r2
}

/** When a put-off ask comes back, as 14:30 in the phone's time zone; null when it is not put off or the time has passed. */
internal fun askBackAt(snoozedUntil: Long?, nowSeconds: Long = System.currentTimeMillis() / 1000, zone: ZoneId = ZoneId.systemDefault()): String? {
    if (snoozedUntil == null || snoozedUntil <= nowSeconds) return null
    return Instant.ofEpochSecond(snoozedUntil).atZone(zone).toLocalTime().format(DateTimeFormatter.ofPattern("HH:mm"))
}

/**
 * HQ's question as a card: each question with its options, HQ's pick already chosen and starred, a line under each option on what it
 * does, Other with the owner's own words, then Not now and Send. It answers a choice HQ cannot make alone; a yes or no to one exact call
 * stays on the approval card.
 */
@Composable
internal fun AskAnswerRow(card: InboxCard, sending: Boolean, offline: Boolean, actions: InboxActions, modifier: Modifier = Modifier) {
    val ask = card.ask ?: return
    // A sign-in waiting for this phone is not a question to weigh: it has its own, shorter face.
    if (ask.signIn != null) {
        SignInAnswer(card, ask, sending, offline, actions, modifier)
        return
    }
    val questions = remember(ask.askId) { AskDrafts.shown(ask) }
    var draft by remember(ask.askId) { mutableStateOf(AskDrafts.initial(questions)) }
    val ready = AskDrafts.ready(questions, draft)
    val enabled = !sending && !offline
    Column(modifier, verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(stringResource(askTierRes(ask.risk)), style = Small, color = Mts.InkMuted)
        askBackAt(ask.snoozedUntil)?.let { time -> Text(stringResource(R.string.ask_back_at, time), style = Small, color = Mts.InkMuted, modifier = Modifier.testTag("ask-snoozed")) }
        questions.forEach { q ->
            val pick = draft[q.id] ?: AskPick()
            AskQuestionBlock(
                q, pick, enabled,
                onPick = { id -> draft = AskDrafts.pickOption(draft, q, id) },
                onOther = { draft = AskDrafts.pickOther(draft, q) },
                onText = { text -> draft = AskDrafts.typeOther(draft, q.id, text) },
            )
        }
        ask.confidence?.let { c ->
            Text(stringResource(R.string.ask_confidence, (c.coerceIn(0.0, 1.0) * 100).toInt().toString()), style = Small, color = Mts.InkMuted)
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            example.hq.spike.ui.helpers.OutlineButton(stringResource(R.string.ask_not_now), Modifier.weight(1f).testTag("ask-not-now"), enabled = enabled) { actions.onAskNotNow(card) }
            PrimaryButton(
                stringResource(if (sending) R.string.ask_sending else R.string.ask_send),
                Modifier.weight(1f).testTag("ask-send"),
                enabled = enabled && ready,
                busy = sending,
            ) { actions.onAskAnswer(card, AskDrafts.answers(questions, draft), AskDrafts.words(questions, draft)) }
        }
        TextButton(stringResource(R.string.ask_dismiss), enabled = enabled) { actions.onClear(card) }
    }
}

/**
 * The card of a sign-in HQ is driving: what to do, the number for the authenticator, and one button for each thing HQ offers, sent
 * on the tap. The sign-in itself is approved in the authenticator, so there is nothing to pick first, no risk word and no Send.
 */
@Composable
private fun SignInAnswer(card: InboxCard, ask: AskFacts, sending: Boolean, offline: Boolean, actions: InboxActions, modifier: Modifier) {
    val question = ask.questions.firstOrNull() ?: return
    var tapped by remember(ask.askId) { mutableStateOf<String?>(null) }
    val questions = listOf(question)
    Column(modifier, verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(question.question, style = HqType.BodyBold, color = Mts.Ink)
        ask.signIn?.number?.let { number ->
            Text(number, style = SignInNumber, color = Mts.Ink, modifier = Modifier.testTag("ask-sign-in-number"))
        }
        askBackAt(ask.snoozedUntil)?.let { time -> Text(stringResource(R.string.ask_back_at, time), style = Small, color = Mts.InkMuted, modifier = Modifier.testTag("ask-snoozed")) }
        question.options.forEach { option ->
            val going = sending && tapped == option.id
            example.hq.spike.ui.helpers.OutlineButton(
                if (going) stringResource(R.string.ask_sending) else option.label,
                Modifier.fillMaxWidth().testTag("ask-option-${option.id}"), enabled = !sending && !offline, maxLines = Int.MAX_VALUE,
            ) {
                tapped = option.id
                val draft = mapOf(question.id to AskPick(listOf(option.id)))
                actions.onAskAnswer(card, AskDrafts.answers(questions, draft), option.label)
            }
        }
    }
}

@Composable
private fun AskQuestionBlock(q: AskQuestion, pick: AskPick, enabled: Boolean, onPick: (String) -> Unit, onOther: () -> Unit, onText: (String) -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (q.header.isNotBlank()) Text(q.header, style = Small, color = Mts.InkMuted)
        Text(q.question, style = HqType.BodyBold, color = Mts.Ink)
        q.options.forEach { o -> AskOptionRow(o, selected = o.id in pick.picked, multi = q.multi, enabled = enabled) { onPick(o.id) } }
        AskChoiceRow(selected = pick.other, multi = q.multi, enabled = enabled, onClick = onOther, tag = "ask-other-${q.id}") {
            Text(stringResource(R.string.ask_other), style = HqType.BodySm, color = Mts.Ink)
        }
        if (pick.other) {
            val shape = RoundedCornerShape(12.dp)
            BasicTextField(
                value = pick.text,
                onValueChange = onText,
                enabled = enabled,
                textStyle = HqType.Body.copy(color = Mts.Ink),
                cursorBrush = SolidColor(Mts.Ink),
                keyboardOptions = HqKeyboard.Sentences,
                modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp).clip(shape).background(Mts.Surface000).border(1.dp, Mts.Line, shape).padding(horizontal = 14.dp, vertical = 12.dp).testTag("ask-other-text-${q.id}"),
                decorationBox = { inner -> Box { if (pick.text.isEmpty()) Text(stringResource(R.string.ask_other_placeholder), style = HqType.Body, color = Mts.InkMuted); inner() } },
            )
        }
    }
}

@Composable
private fun AskOptionRow(o: AskOption, selected: Boolean, multi: Boolean, enabled: Boolean, onClick: () -> Unit) {
    AskChoiceRow(selected, multi, enabled, onClick, tag = "ask-option-${o.id}") {
        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(o.label, style = HqType.BodySm, color = Mts.Ink)
            if (o.recommended) Text("★ " + stringResource(R.string.ask_recommended), style = Small, color = Mts.BrandGreen)
            o.description?.let { Text(it, style = Small, color = Mts.InkMuted) }
            o.consequence?.let { Text(it, style = Small, color = Mts.InkMuted) }
        }
    }
}

/** One tappable choice: a round mark for one pick, a square one for several, and the words beside it. At least 48 dp tall. */
@Composable
private fun AskChoiceRow(selected: Boolean, multi: Boolean, enabled: Boolean, onClick: () -> Unit, tag: String, content: @Composable () -> Unit) {
    val shape = RoundedCornerShape(12.dp)
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp).clip(shape).background(if (selected) Mts.Surface200 else Mts.Surface100)
            .border(1.dp, if (selected) Mts.BrandGreen else Mts.Hairline, shape)
            .selectable(selected = selected, enabled = enabled, role = if (multi) Role.Checkbox else Role.RadioButton, onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 10.dp).testTag(tag),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        val markShape = if (multi) RoundedCornerShape(6.dp) else CircleShape
        Box(Modifier.size(22.dp).border(2.dp, if (selected) Mts.BrandGreen else Mts.Line, markShape).padding(4.dp)) {
            if (selected) Box(Modifier.fillMaxSize().background(Mts.BrandGreen, markShape))
        }
        Box(Modifier.weight(1f)) { content() }
    }
}
