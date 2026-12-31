package example.hq.spike.talk

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.download.DlState
import example.hq.spike.download.Downloads
import example.hq.spike.download.Item
import example.hq.spike.download.Op
import example.hq.spike.ui.download.DownloadDialogs
import example.hq.spike.ui.download.DownloadRow
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.shell.Words
import example.hq.spike.ui.shell.rememberWords
import example.hq.spike.ui.theme.HqKeyboard
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import java.util.Locale

/** What the screen shows before a talk. [missing] is null while the phone is being looked at. */
data class TalkSetup(val missing: List<Item>?, val download: DlState = DlState.Ready, val voice: TalkSpeaker = TalkSpeaker.entries.first(), /** The one from before spoke. */ val older: Boolean = false, val usual: TalkUsual.Usual? = null, val micOff: Boolean = false, /** Null while HQ has not said, or is too old to. */ val away: TalkAway? = null, val placing: TalkPlacing.State = TalkPlacing.State.Idle)

class TalkActions(
    val onClose: () -> Unit = {}, val onStart: () -> Unit = {}, val onOp: (Item, Op) -> Unit = { _, _ -> }, /** Unpacks once more what arrived and could not be opened. */ val onPlaceAgain: () -> Unit = {}, val onVoice: (TalkSpeaker) -> Unit = {},
    /** Lets a provider's model answer or not, or picks which. */
    val onAway: (Boolean) -> Unit = {}, val onAwayModel: (String) -> Unit = {},
    val onAct: (org.json.JSONObject) -> Unit = {}, val onEnd: () -> Unit = {}, val onOpenChat: () -> Unit = {}, /** Shows the card with this id, or whatever waits, over the talk, which goes on. */
    val onWaiting: (String?) -> Unit = {},
    val onForget: () -> Unit = {}, val onCopy: () -> Unit = {}, val onAppInfo: () -> Unit = {},
)

/** The words of the talk screen, from the catalogue. */
object TalkWords {
    fun now(w: Words, s: TalkState): String = w.s(
        when {
            s.phase == TalkPhase.Opening -> R.string.talk_getting_ready
            s.phase == TalkPhase.Closing -> R.string.talk_closing
            s.muted && s.mood == TalkMood.Listening -> R.string.talk_muted
            s.mood == TalkMood.Thinking -> R.string.talk_thinking
            s.mood == TalkMood.Speaking -> R.string.talk_speaking
            else -> R.string.talk_listening
        },
    )

    fun slip(w: Words, slip: String): String? = when (slip) {
        "no_answer" -> w.s(R.string.talk_slip_no_answer)
        "no_line" -> w.s(R.string.talk_slip_no_line)
        "no_hq" -> w.s(R.string.talk_slip_no_hq)
        "not_handed" -> w.s(R.string.talk_slip_not_handed)
        else -> null
    }

    fun came(w: Words, came: String?): String = w.s(
        when (came) {
            "done" -> R.string.talk_job_done
            "failed" -> R.string.talk_job_failed
            "needs_tap" -> R.string.talk_job_needs_tap
            else -> R.string.talk_job_working
        },
    )

    /** Whether the words are in the chat. */
    fun saved(s: TalkState): Boolean = s.how == "saved" || ((s.how == "failed" || s.how == TalkSession.BROKE_OFF) && s.lines.isNotEmpty())

    fun over(w: Words, s: TalkState): String = w.s(
        when {
            s.how?.startsWith(TalkSession.NO) == true -> R.string.talk_title
            saved(s) -> R.string.talk_over_saved
            s.how == "not_saved" -> R.string.talk_over_not_saved
            else -> R.string.talk_over_nothing
        },
    )

    /** Why it ended or never began, when that needs saying. */
    fun why(w: Words, s: TalkState): String? = when (s.how) {
        "failed" -> w.s(
            when (s.why) {
                TalkTrouble.Parts.wire -> R.string.talk_fail_parts
                TalkTrouble.Silent.wire -> R.string.talk_phone_fail_silent
                TalkTrouble.NoSpeaker.wire -> R.string.talk_phone_fail_speaker
                TalkTrouble.Voice.wire -> R.string.talk_fail_voice
                else -> R.string.talk_phone_fail_microphone
            },
        )
        TalkSession.BROKE_OFF -> w.s(R.string.talk_phone_broke_off)
        TalkSession.NO + "busy" -> w.s(R.string.talk_phone_busy)
        TalkSession.NO + "no_model" -> w.s(R.string.talk_phone_no_model)
        TalkSession.NO + "version" -> w.s(R.string.talk_phone_version)
        TalkSession.NO + "no_hq" -> w.s(R.string.talk_phone_no_hq)
        TalkSession.NO + "old_hq" -> w.s(R.string.talk_no_old_hq)
        TalkSession.NO + NO_FAR_HQ -> w.s(R.string.talk_phone_no_far_hq)
        else -> if (s.how?.startsWith(TalkSession.NO) == true) w.s(R.string.talk_phone_no_lender) else null
    }

    /** It never began for want of a model, which the owner can change on the spot. */
    val NO_MODEL = listOf("no_lender", "busy", "no_model", "version").map { TalkSession.NO + it }

    fun usual(w: Words, u: TalkUsual.Usual): String = listOfNotNull(
        w.s(R.string.talk_usual, seconds(u.half), seconds(u.most)),
        u.parts?.let { w.s(R.string.talk_usual_parts, seconds(it.hear), seconds(it.think), seconds(it.voice)) },
    ).joinToString(" ")

    private fun seconds(ms: Long) = String.format(Locale.ROOT, "%.1f", ms / 1000.0)

    fun plain(w: Words, lines: List<TalkSaid>): String = lines.joinToString("\n") { (if (it.owner) w.s(R.string.talk_you) else HQ) + ": " + it.text }

    private const val HQ = "HQ"
}

@Composable
fun TalkScreen(state: TalkState, setup: TalkSetup, note: String?, act: TalkActions) {
    val w = rememberWords()
    Column(Modifier.fillMaxSize().background(Mts.Surface000).systemBarsPadding().imePadding().padding(horizontal = 20.dp), horizontalAlignment = Alignment.CenterHorizontally) {
        Row(Modifier.fillMaxWidth().padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(w.s(R.string.talk_title), Modifier.weight(1f).semantics { heading() }, style = HqType.ScreenTitle, color = Mts.Ink)
            val close = w.s(R.string.close)
            Box(Modifier.size(48.dp).clip(CircleShape).clickable(role = Role.Button, onClickLabel = close, onClick = act.onClose), contentAlignment = Alignment.Center) { Icon(HqIcons.Close, close, Modifier.size(24.dp), tint = Mts.Ink) }
        }
        when (state.phase) {
            TalkPhase.Setup -> Before(w, setup, act)
            TalkPhase.Over -> After(w, state, setup, note, act)
            else -> During(w, state, act)
        }
    }
}

@Composable
private fun ColumnScope.Before(w: Words, setup: TalkSetup, act: TalkActions) {
    Column(Modifier.fillMaxWidth().weight(1f).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(16.dp)) {
        Text(w.s(R.string.talk_phone_intro), style = HqType.Body, color = Mts.Ink)
        val next = setup.missing?.firstOrNull()
        when {
            setup.placing is TalkPlacing.State.On -> Card {
                Text(w.s(R.string.talk_phone_placing), Modifier.semantics { liveRegion = LiveRegionMode.Polite }, style = HqType.BodyBold, color = Mts.Ink)
                LinearProgressIndicator(progress = { setup.placing.percent / 100f }, Modifier.fillMaxWidth().heightIn(max = 4.dp).clip(RoundedCornerShape(2.dp)), color = Mts.BrandBlue, trackColor = Mts.Surface200)
                Text(w.s(R.string.talk_phone_placing_note, "${setup.placing.percent}%"), style = HqType.BodySm, color = Mts.InkMuted)
            }
            setup.placing == TalkPlacing.State.Failed && next != null -> Card {
                Text(w.s(R.string.talk_phone_place_failed), style = HqType.BodySm, color = Mts.Amber)
                Wide(w.s(R.string.dl_btn_try_again), onClick = act.onPlaceAgain)
            }
            setup.missing == null -> Text(w.s(R.string.talk_phone_unpacking), style = HqType.BodySm, color = Mts.InkMuted)
            next != null -> Card {
                Text(w.s(R.string.talk_phone_need), style = HqType.BodySm, color = Mts.Ink)
                // The speech model's own row names it.
                if (!next.speech) Text(next.name, style = HqType.BodyBold, color = Mts.Ink)
                DownloadRow(next, setup.download, { act.onOp(next, it) })
                DownloadDialogs(next, setup.download) { Downloads.get(next.id) }
                setup.missing.getOrNull(1)?.let { Text(w.s(R.string.talk_phone_left, it.name), style = HqType.BodySm, color = Mts.InkMuted) }
            }
            else -> Choices(w, setup, act)
        }
        if (setup.micOff) Text(w.s(R.string.assist_mic_blocked), style = HqType.BodySm, color = Mts.Amber)
    }
    if (setup.missing?.isEmpty() == true) Box(Modifier.padding(vertical = 12.dp)) { Wide(if (setup.micOff) w.s(R.string.assist_open_android) else w.s(R.string.talk_start), filled = true, onClick = if (setup.micOff) act.onAppInfo else act.onStart) }
}

@Composable
private fun Choices(w: Words, setup: TalkSetup, act: TalkActions) {
    Text(w.s(R.string.talk_voice), style = HqType.Group, color = Mts.InkMuted)
    OneOf(TalkSpeaker.entries.map { w.s(it.label) }, setup.voice.ordinal) { act.onVoice(TalkSpeaker.entries[it]) }
    if (setup.older) Text(w.s(R.string.talk_phone_voice_older), style = HqType.BodySm, color = Mts.Amber)
    setup.away?.let { Away(w, it, act) }
    Text(w.s(R.string.talk_phone_cut_in), style = HqType.BodySm, color = Mts.InkMuted)
    Text(w.s(R.string.talk_mic_note) + " " + w.s(R.string.talk_phone_leave), style = HqType.BodySm, color = Mts.InkMuted)
    setup.usual?.let { Text(TalkWords.usual(w, it), style = HqType.BodySm, color = Mts.InkMuted) }
}

@Composable
private fun OneOf(names: List<String>, at: Int, onPick: (Int) -> Unit) {
    Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(Mts.Surface100)) {
        for ((i, name) in names.withIndex()) {
            val on = i == at
            Box(
                Modifier.weight(1f).heightIn(min = 48.dp).clip(RoundedCornerShape(12.dp)).background(if (on) Mts.Surface200 else Color.Transparent)
                    .selectable(on, role = Role.RadioButton) { onPick(i) }.padding(horizontal = 8.dp, vertical = 6.dp),
                contentAlignment = Alignment.Center,
            ) { Text(name, style = if (on) HqType.BodyBold else HqType.Body, color = if (on) Mts.Ink else Mts.InkMuted, textAlign = TextAlign.Center) }
        }
    }
}

/** Who answers while no computer lends its model. Off, there is no talk then. */
@Composable
private fun Away(w: Words, away: TalkAway, act: TalkActions) {
    val now = away.now ?: return
    Text(w.s(R.string.talk_away), style = HqType.Group, color = Mts.InkMuted)
    OneOf(listOf(w.s(R.string.talk_lend_off), w.s(R.string.talk_away_on)), if (away.on) 1 else 0) { act.onAway(it == 1) }
    if (away.on && away.models.size > 1) Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(Mts.Surface100)) {
        for (model in away.models) {
            val on = model.id == now.id
            Column(
                Modifier.fillMaxWidth().heightIn(min = 48.dp).background(if (on) Mts.Surface200 else Color.Transparent)
                    .selectable(on, role = Role.RadioButton) { act.onAwayModel(model.id) }.padding(horizontal = 16.dp, vertical = 8.dp),
                verticalArrangement = Arrangement.Center,
            ) {
                Text(model.model, style = if (on) HqType.BodyBold else HqType.Body, color = if (on) Mts.Ink else Mts.InkMuted)
                Text(model.who, style = HqType.BodySm, color = Mts.InkMuted)
            }
        }
    }
    Text(w.s(R.string.talk_away_note, now.who), style = HqType.BodySm, color = Mts.InkMuted)
}

@Composable
private fun ColumnScope.During(w: Words, s: TalkState, act: TalkActions) {
    // A phone on its side has no height for one column: what HQ is doing and the buttons go beside the words.
    BoxWithConstraints(Modifier.fillMaxWidth().weight(1f)) {
        if (maxHeight < SHORT.dp && maxWidth > maxHeight) Row(Modifier.fillMaxSize(), horizontalArrangement = Arrangement.spacedBy(20.dp)) {
            Column(Modifier.weight(1f).fillMaxHeight(), horizontalAlignment = Alignment.CenterHorizontally) {
                Column(Modifier.weight(1f).verticalScroll(rememberScrollState()), horizontalAlignment = Alignment.CenterHorizontally) { Doing(w, s, act) }
                Buttons(w, s, act)
            }
            Column(Modifier.weight(1.4f).fillMaxHeight()) { Talked(w, s, act) }
        } else Column(Modifier.fillMaxSize(), horizontalAlignment = Alignment.CenterHorizontally) {
            Doing(w, s, act)
            Talked(w, s, act)
            Buttons(w, s, act)
        }
    }
}

@Composable
private fun Doing(w: Words, s: TalkState, act: TalkActions) {
    Orb(s, s.phase == TalkPhase.On, if (s.cards.isEmpty() && !s.planning) ORB else SMALL_ORB)
    Text(TalkWords.now(w, s), Modifier.padding(top = 8.dp, bottom = 8.dp).semantics { liveRegion = LiveRegionMode.Polite }, style = HqType.BodyBold, color = Mts.Ink)
    s.cloud?.let { Text(w.s(R.string.talk_away_now, it), Modifier.padding(bottom = 8.dp), style = HqType.BodySm, color = Mts.Amber, textAlign = TextAlign.Center) }
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Pill(w.s(if (s.planning) R.string.talk_plan_on else R.string.talk_plan), s.phase == TalkPhase.On, on = s.planning) { act.onAct(TalkAct.plan(!s.planning)) }
        Pill(w.s(if (s.offRecord) R.string.talk_off_record_on else R.string.talk_off_record), s.phase == TalkPhase.On, on = s.offRecord) { act.onAct(TalkAct.offRecord(!s.offRecord)) }
    }
}

@Composable
private fun ColumnScope.Talked(w: Words, s: TalkState, act: TalkActions) {
    // The plan and the words take turns in the one place: a small phone has no room for both.
    var planOpen by rememberSaveable { mutableStateOf(false) }
    if (s.planning || !s.plan.isEmpty) PlanBar(w, s.plan, planOpen) { planOpen = !planOpen }
    // What waits scrolls in a space of its own, so that it never takes the place of the words or of the buttons, and the words
    // get all that it leaves.
    Layout(
        contents = listOf(
            { if (planOpen && !s.plan.isEmpty) PlanNotes(w, s.plan, Modifier.fillMaxSize().verticalScroll(rememberScrollState())) else Lines(w, s, Modifier.fillMaxSize()) },
            {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    s.slip?.let { TalkWords.slip(w, it) }?.let { Text(it, Modifier.fillMaxWidth(), style = HqType.BodySm, color = Mts.Amber) }
                    for (job in s.jobs.takeLast(if (s.cards.isEmpty()) JOBS_SHOWN else 1)) Job(w, job) { act.onWaiting(null) }
                    if (s.phase == TalkPhase.On) Waiting(w, s, act)
                }
            },
        ),
        modifier = Modifier.weight(1f).fillMaxWidth(),
    ) { (words, waits), space ->
        val below = waits.map { it.measure(space.copy(minHeight = 0, maxHeight = (space.maxHeight * WAITING_SHARE / (1 + WAITING_SHARE)).toInt())) }
        val left = space.maxHeight - below.sumOf { it.height }
        val above = words.map { it.measure(space.copy(minHeight = left, maxHeight = left)) }
        layout(space.maxWidth, space.maxHeight) {
            above.forEach { it.place(0, 0) }
            below.forEach { it.place(0, left) }
        }
    }
    TypeInstead(w, s.phase == TalkPhase.On) { act.onAct(TalkAct.type(it)) }
}

/** What the plan is called and how far it is. A tap shows it in the place of the words. */
@Composable
private fun PlanBar(w: Words, plan: TalkPlan, open: Boolean, onTap: () -> Unit) {
    val card = Modifier.fillMaxWidth().padding(top = 8.dp).clip(RoundedCornerShape(12.dp)).background(Mts.Surface100)
    if (plan.isEmpty) return Text(w.s(R.string.talk_plan_empty), card.padding(12.dp), style = HqType.BodySm, color = Mts.InkMuted)
    Row(
        card.clickable(role = Role.Button, onClick = onTap).heightIn(min = 48.dp).padding(horizontal = 12.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            if (plan.about.isNotEmpty()) Text(plan.about, style = HqType.BodyBold, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(w.s(R.string.talk_plan_count, plan.decided.size.toString(), plan.steps.size.toString(), plan.open.size.toString()), style = HqType.BodySm, color = Mts.InkMuted)
        }
        Text(w.s(if (open) R.string.talk_plan_hide else R.string.talk_plan_show), style = HqType.BodySmBold, color = Mts.BrandBlue)
    }
}

@Composable
private fun PlanNotes(w: Words, plan: TalkPlan, modifier: Modifier = Modifier) {
    Column(modifier.fillMaxWidth().padding(vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        if (plan.goal.isNotEmpty()) Text(plan.goal, style = HqType.Body, color = Mts.Ink)
        for ((title, points) in listOf(R.string.talk_plan_decided to plan.decided, R.string.talk_plan_steps to plan.steps, R.string.talk_plan_open to plan.open)) {
            if (points.isEmpty()) continue
            Text(w.s(title), Modifier.padding(top = 8.dp).semantics { heading() }, style = HqType.Group, color = Mts.InkMuted)
            for ((i, point) in points.withIndex()) Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(if (title == R.string.talk_plan_steps) "${i + 1}." else "\u2022", style = HqType.Body, color = Mts.InkMuted)
                Text(point, style = HqType.Body, color = Mts.Ink)
            }
        }
    }
}

@Composable
private fun Job(w: Words, job: TalkJob, onWaiting: () -> Unit) {
    val words = @Composable { modifier: Modifier -> Text(job.words, modifier, style = HqType.BodySm, color = Mts.Ink, maxLines = 2, overflow = TextOverflow.Ellipsis) }
    val came = @Composable { Text(TalkWords.came(w, job.came), style = HqType.BodySmBold, color = when (job.came) { "failed", "needs_tap" -> Mts.Amber; "done" -> Mts.BrandGreen; else -> Mts.InkMuted }) }
    val card = Modifier.fillMaxWidth().padding(top = 6.dp).clip(RoundedCornerShape(12.dp)).background(Mts.Surface100)
        .then(if (job.came == "needs_tap") Modifier.clickable(role = Role.Button, onClickLabel = w.s(R.string.talk_job_open), onClick = onWaiting) else Modifier)
        .heightIn(min = 48.dp).padding(horizontal = 12.dp, vertical = 8.dp)
    // Large text needs the whole width for each.
    if (LocalDensity.current.fontScale >= STACK_FONT_SCALE) Column(card) { words(Modifier); came() }
    else Row(card, horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) { words(Modifier.weight(1f)); came() }
}

/** What waits for the owner. A question is answered here; a request opens as its own card, where the yes is given. */
@Composable
private fun Waiting(w: Words, s: TalkState, act: TalkActions) {
    for (card in s.cards.take(CARDS_SHOWN)) Column(
        Modifier.fillMaxWidth().padding(top = 6.dp).clip(RoundedCornerShape(12.dp)).background(Mts.Surface100).border(1.dp, Mts.Amber, RoundedCornerShape(12.dp)).padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(card.question ?: card.title, style = HqType.BodyBold, color = Mts.Ink, maxLines = 4, overflow = TextOverflow.Ellipsis)
        if (card.question == null && card.about.isNotEmpty()) Text(card.about, style = HqType.BodySm, color = Mts.InkMuted, maxLines = 2, overflow = TextOverflow.Ellipsis)
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            for ((id, label) in card.options) Pill(label, true) { act.onAct(TalkAct.pick(card.id, id)) }
            if (card.question == null) Pill(w.s(R.string.approval_banner_review), true) { act.onWaiting(card.id) }
            if (card.declines) Pill(w.s(if (card.question == null) R.string.notice_action_decline else R.string.talk_card_dismiss), true) { act.onAct(TalkAct.decline(card.id)) }
        }
    }
    val more = s.older + (s.cards.size - CARDS_SHOWN).coerceAtLeast(0)
    if (more > 0) Text(
        w.n(R.plurals.talk_waiting_older, more, more.toString()), Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(role = Role.Button) { act.onWaiting(null) }.padding(vertical = 14.dp),
        style = HqType.BodySmBold, color = Mts.BrandBlue,
    )
}

@Composable
private fun Buttons(w: Words, s: TalkState, act: TalkActions) {
    val live = s.phase == TalkPhase.On
    Row(Modifier.fillMaxWidth().padding(vertical = 12.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        // Where Stop speaking stands there is nothing to mute: HQ is not listening, or is being cut in on.
        if (s.mood == TalkMood.Speaking) Pill(w.s(R.string.talk_quiet), live, modifier = Modifier.weight(1f)) { act.onAct(TalkAct.quiet()) }
        else Pill(w.s(if (s.muted) R.string.talk_unmute else R.string.talk_mute), live, on = s.muted, modifier = Modifier.weight(1f)) { act.onAct(TalkAct.mute(!s.muted)) }
        Pill(w.s(R.string.talk_end), s.phase != TalkPhase.Closing, danger = true, modifier = Modifier.weight(1f), onClick = act.onEnd)
    }
}

/** What HQ is doing, as a round shape that grows with the person's voice. The words under it say the same. */
@Composable
private fun Orb(s: TalkState, live: Boolean, size: Int) {
    val loud = if (live && s.mood == TalkMood.Listening && !s.muted) s.level / 100f else 0f
    val grown by animateFloatAsState(QUIET_ORB + (1 - QUIET_ORB) * loud)
    val color = when {
        !live || s.muted && s.mood == TalkMood.Listening -> Mts.Surface200
        s.mood == TalkMood.Speaking -> Mts.BrandGreen
        s.mood == TalkMood.Thinking -> Mts.BrandIndigo
        else -> Mts.BrandBlue
    }
    Box(Modifier.padding(top = 8.dp).size(size.dp), contentAlignment = Alignment.Center) {
        Box(Modifier.size(size.dp).graphicsLayer { scaleX = grown; scaleY = grown }.background(color.copy(alpha = 0.25f), CircleShape))
        Box(Modifier.size((size * QUIET_ORB).dp).background(color, CircleShape))
    }
}

@Composable
private fun Lines(w: Words, s: TalkState, modifier: Modifier) {
    val scroll = rememberScrollState()
    LaunchedEffect(s.lines.size, s.partial, s.saying, scroll.maxValue) { scroll.animateScrollTo(scroll.maxValue) }
    Column(modifier.fillMaxWidth().padding(vertical = 12.dp).verticalScroll(scroll), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        for (line in s.lines) Said(line.owner, line.text, false)
        if (s.partial.isNotEmpty()) Said(true, s.partial, true)
        if (s.saying.isNotEmpty()) Said(false, s.saying, true)
        if (s.looking.isNotEmpty()) Text(w.s(R.string.talk_looking, s.looking), style = HqType.BodySm, color = Mts.InkMuted)
        if (s.phase == TalkPhase.On && s.lines.isEmpty() && s.partial.isEmpty() && s.saying.isEmpty()) Text(w.s(R.string.talk_first), Modifier.fillMaxWidth(), style = HqType.Body, color = Mts.InkMuted, textAlign = TextAlign.Center)
    }
}

@Composable
private fun Said(owner: Boolean, text: String, now: Boolean) {
    Row(Modifier.fillMaxWidth(), horizontalArrangement = if (owner) Arrangement.End else Arrangement.Start) {
        Text(
            text,
            Modifier.padding(start = if (owner) 40.dp else 0.dp, end = if (owner) 0.dp else 40.dp).clip(RoundedCornerShape(14.dp)).background(if (owner) Mts.Surface200 else Mts.Surface100).padding(horizontal = 12.dp, vertical = 8.dp),
            style = HqType.Body, color = if (now) Mts.InkMuted else Mts.Ink,
        )
    }
}

@Composable
private fun TypeInstead(w: Words, live: Boolean, onSend: (String) -> Unit) {
    var text by remember { mutableStateOf("") }
    val send = { if (text.isNotBlank()) { onSend(text.trim()); text = "" } }
    Row(Modifier.fillMaxWidth().padding(top = 8.dp).clip(RoundedCornerShape(12.dp)).background(Mts.Surface100), verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.weight(1f).padding(12.dp)) {
            if (text.isEmpty()) Text(w.s(R.string.talk_type), style = HqType.Body, color = Mts.InkMuted)
            BasicTextField(
                text, { text = it }, Modifier.fillMaxWidth().heightIn(max = 96.dp), enabled = live, textStyle = HqType.Body.copy(color = Mts.Ink), cursorBrush = SolidColor(Mts.Ink),
                keyboardOptions = HqKeyboard.Sentences.copy(imeAction = ImeAction.Send), keyboardActions = KeyboardActions(onSend = { send() }),
            )
        }
        if (text.isNotBlank()) Box(Modifier.heightIn(min = 48.dp).clickable(enabled = live, role = Role.Button, onClick = send).padding(horizontal = 16.dp), contentAlignment = Alignment.Center) { Text(w.s(R.string.talk_send), style = HqType.BodyBold, color = Mts.Ink) }
    }
}

@Composable
private fun ColumnScope.After(w: Words, s: TalkState, setup: TalkSetup, note: String?, act: TalkActions) {
    Column(Modifier.fillMaxWidth().weight(1f).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        if (s.how?.startsWith(TalkSession.NO) != true) Text(TalkWords.over(w, s), Modifier.semantics { heading(); liveRegion = LiveRegionMode.Polite }, style = HqType.H2, color = Mts.Ink)
        TalkWords.why(w, s)?.let { Text(it, Modifier.semantics { liveRegion = LiveRegionMode.Polite }, style = HqType.Body, color = Mts.Ink) }
        if (s.how in TalkWords.NO_MODEL) setup.away?.let { Away(w, it, act) }
        note?.let { Text(it, Modifier.semantics { liveRegion = LiveRegionMode.Polite }, style = HqType.BodySm, color = Mts.InkMuted) }
        if (!s.plan.isEmpty) Card { if (s.plan.about.isNotEmpty()) Text(s.plan.about, style = HqType.BodyBold, color = Mts.Ink); PlanNotes(w, s.plan) }
        for (line in s.lines) Said(line.owner, line.text, false)
        setup.usual?.let { Text(TalkWords.usual(w, it), style = HqType.BodySm, color = Mts.InkMuted) }
    }
    Column(Modifier.fillMaxWidth().padding(vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (TalkWords.saved(s)) Wide(w.s(R.string.talk_over_open), onClick = act.onOpenChat)
        if (s.how == "not_saved" && s.lines.isNotEmpty()) Wide(w.s(R.string.talk_over_copy), onClick = act.onCopy)
        if (s.how == "saved" && note == null) Wide(w.s(R.string.talk_over_forget), onClick = act.onForget)
        Wide(w.s(if (s.how?.startsWith(TalkSession.NO) == true) R.string.dl_btn_try_again else R.string.talk_again), filled = true, onClick = act.onStart)
    }
}

@Composable
private fun Card(content: @Composable ColumnScope.() -> Unit) {
    val shape = RoundedCornerShape(12.dp)
    Column(Modifier.fillMaxWidth().clip(shape).background(Mts.Surface100).border(1.dp, Mts.Line, shape).padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp), content = content)
}

@Composable
private fun Wide(label: String, filled: Boolean = false, onClick: () -> Unit) {
    Box(
        Modifier.fillMaxWidth().heightIn(min = 48.dp).clip(CircleShape).then(if (filled) Modifier.background(Mts.BrandGreen) else Modifier.border(1.dp, Mts.Line, CircleShape))
            .clickable(role = Role.Button, onClick = onClick).padding(horizontal = 24.dp, vertical = 8.dp),
        contentAlignment = Alignment.Center,
    ) { Text(label, style = HqType.BodyBold, color = if (filled) Mts.OnGreen else Mts.Ink, textAlign = TextAlign.Center) }
}

@Composable
private fun Pill(label: String, enabled: Boolean, on: Boolean = false, danger: Boolean = false, modifier: Modifier = Modifier, onClick: () -> Unit) {
    Box(
        modifier.heightIn(min = 48.dp).clip(CircleShape).background(if (danger) Mts.Danger else if (on) Mts.BrandBlue else Mts.Surface200)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick).padding(horizontal = 18.dp, vertical = 8.dp),
        contentAlignment = Alignment.Center,
    ) { Text(label, style = HqType.BodyBold, color = when { !enabled -> Mts.InkMuted; danger -> Mts.OnDanger; on -> Mts.Surface000; else -> Mts.Ink }, textAlign = TextAlign.Center) }
}

private const val ORB = 96
/** While something waits, which needs the room more. */
private const val SMALL_ORB = 48
/** Under this height, and wider than high, the talk is in two columns. */
private const val SHORT = 420
private const val STACK_FONT_SCALE = 1.5f
/** The size of the shape while nobody speaks, as a share of the whole. */
private const val QUIET_ORB = 0.6f
private const val JOBS_SHOWN = 3
/** One at a time, the one just named or read out first. The rest are a tap away. */
private const val CARDS_SHOWN = 1
/** Of the room for the words and what waits, the most that what waits may have, against 1 for the words. */
private const val WAITING_SHARE = 1.8f
