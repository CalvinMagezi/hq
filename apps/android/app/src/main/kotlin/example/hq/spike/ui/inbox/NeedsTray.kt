package example.hq.spike.ui.inbox

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.ui.chat.blocks.IconAction
import example.hq.spike.ui.helpers.OutlineButton
import example.hq.spike.ui.secrets.SecretRequestCard
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.shell.consumeTouches
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

/**
 * The Needs you tray: what holds work up, brought along to the screens that do not show the cards. A strip with what has
 * waited longest and its buttons, and a page over the current screen that steps through all of them on the same cards as
 * Needs you.
 */
object NeedsTray {
    /** The cards that hold work up, the one that has waited longest first. A silenced topic stays quiet. */
    fun held(ui: InboxUi): List<InboxCard> = ui.shownNeeds.filter { it.blocks && !it.silenced }.sortedBy { it.createdAt }

    /** The ids the tray speaks for, secret requests included, so a strip that was put away comes back for a new one. */
    fun ids(ui: InboxUi): Set<String> = held(ui).map { it.id }.toSet() + ui.secrets.map { it.requestId }

    /** The place in [ids] to show: the card last looked at while it waits, else whatever took its place. */
    fun at(ids: List<String>, id: String?, last: Int): Int {
        val found = ids.indexOf(id)
        return if (found >= 0) found else last.coerceIn(0, (ids.size - 1).coerceAtLeast(0))
    }

    /** The buttons the strip draws itself; anything else is answered after reading it. */
    enum class Buttons { AllowOrNot, StopOrGo, Review }

    fun buttons(card: InboxCard): Buttons = when {
        card.kind == CardKind.DeskCap || card.kind == CardKind.PausedHelper -> Buttons.StopOrGo
        card.canAllow && (card.kind == CardKind.Approval || card.kind == CardKind.HelperAsks) -> Buttons.AllowOrNot
        else -> Buttons.Review
    }
}

/** The closed tray. [onHide] puts it away until something new waits, so it never keeps a button under it out of reach. */
@Composable
fun NeedsTrayStrip(ui: InboxUi, actions: InboxActions, onReview: (InboxCard?) -> Unit, onMore: () -> Unit, onHide: () -> Unit) {
    val held = NeedsTray.held(ui)
    val total = held.size + ui.secrets.size
    if (total == 0) return
    val card = held.firstOrNull()
    val answer = card?.let { ui.answering[it.id] }
    val free = answer != Answer.Sending && !ui.offline
    val shape = RoundedCornerShape(16.dp)
    Column(
        Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 8.dp).clip(shape).background(Mts.Surface100).border(1.dp, Mts.Amber, shape)
            .padding(12.dp).testTag("needs-tray"),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Column(Modifier.weight(1f).clickable(role = Role.Button) { onReview(card) }) {
                Text(card?.title ?: stringResource(R.string.approval_banner_label), style = HqType.BodyBold, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
                val line = card?.sends?.lines?.joinToString(" ")?.ifBlank { null } ?: card?.body?.ifBlank { null }
                line?.let { Text(it, style = HqType.BodySm, color = Mts.InkMuted, maxLines = 2, overflow = TextOverflow.Ellipsis) }
                card?.topic?.let { InTopicLine(it) }
            }
            IconAction(HqIcons.Close, stringResource(R.string.close), iconSize = 20.dp) { onHide() }
        }
        (answer as? Answer.Failed)?.let { Text(stringResource(R.string.approval_banner_failed), style = HqType.BodySm, color = Mts.Amber) }
        if (total > 1) Text(
            stringResource(R.string.approval_banner_more, (total - 1).toString()), style = HqType.BodySmBold, color = Mts.BrandBlue,
            modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(role = Role.Button) { onMore() }.padding(vertical = 14.dp).testTag("needs-tray-more"),
        )
        when (card?.let { NeedsTray.buttons(it) } ?: NeedsTray.Buttons.Review) {
            NeedsTray.Buttons.AllowOrNot -> {
                val c = card!!
                OutlineButton(stringResource(R.string.inbox_decline), Modifier.fillMaxWidth(), enabled = free, maxLines = Int.MAX_VALUE) { actions.onNotNow(c) }
                if (c.loses) {
                    DangerButton(c.verb?.let { stringResource(R.string.approval_allow_verb, it) } ?: stringResource(R.string.inbox_allow), Modifier.fillMaxWidth(), enabled = free, maxLines = Int.MAX_VALUE) { actions.onAllow(c) }
                } else {
                    PrimaryButton(if (c.allowLabel == "Allow") stringResource(R.string.notice_action_allow_once) else c.allowLabel, Modifier.fillMaxWidth(), enabled = free, maxLines = Int.MAX_VALUE) { actions.onAllow(c) }
                }
            }
            NeedsTray.Buttons.StopOrGo -> {
                val c = card!!
                val cap = c.kind == CardKind.DeskCap
                OutlineButton(stringResource(if (cap) R.string.desk_cap_stop else R.string.paused_helper_stop), Modifier.fillMaxWidth(), enabled = free, maxLines = Int.MAX_VALUE) { actions.onNotNow(c) }
                PrimaryButton(stringResource(if (cap) R.string.desk_cap_raise else R.string.paused_helper_resume), Modifier.fillMaxWidth(), enabled = free, maxLines = Int.MAX_VALUE) { actions.onAllow(c) }
            }
            NeedsTray.Buttons.Review -> OutlineButton(stringResource(R.string.approval_banner_review), Modifier.fillMaxWidth()) { onReview(card) }
        }
    }
}

/** The open tray: a page over the current screen with one waiting card at a time. It closes itself when none is left. */
@Composable
fun NeedsTrayPage(ui: InboxUi, actions: InboxActions, at: String, onAt: (String) -> Unit, onClose: () -> Unit) {
    val held = NeedsTray.held(ui)
    val ids = held.map { it.id } + ui.secrets.map { it.requestId }
    var last by remember { mutableIntStateOf(0) }
    LaunchedEffect(ids.isEmpty()) { if (ids.isEmpty()) onClose() }
    BackHandler { onClose() }
    if (ids.isEmpty()) return
    val index = NeedsTray.at(ids, at, last)
    last = index
    Column(Modifier.fillMaxSize().background(Mts.Surface000).consumeTouches().statusBarsPadding().navigationBarsPadding().testTag("needs-tray-page")) {
        Row(Modifier.fillMaxWidth().heightIn(min = 64.dp).padding(start = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            IconAction(HqIcons.ArrowBack, stringResource(R.string.close), iconSize = 24.dp) { onClose() }
            Text(stringResource(R.string.inbox_tab_needs), style = HqType.BodyBold, color = Mts.Ink, modifier = Modifier.padding(start = 4.dp))
        }
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            val batch = BatchApprove.pick(ui.shownNeeds)
            BatchApproveCard(batch, ui.batchBusy, ui.offline, ui.batchNote) { actions.onApproveLowRisk(batch) }
            val card = held.getOrNull(index)
            if (card != null) {
                key(card.id) { NeedCard(card, ui.answering[card.id], ui.offline, actions, onTakeLook = { actions.onDetails(it) }, starters = ui.sandboxStarters) }
            } else {
                val secret = ui.secrets[index - held.size]
                key(secret.requestId) { SecretRequestCard(secret, actions.onSecretFulfill, actions.onSecretCancel, actions.onSecretResolved) }
            }
        }
        if (ids.size > 1) Row(Modifier.fillMaxWidth().padding(16.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlineButton(stringResource(R.string.tray_previous), Modifier.weight(1f), enabled = index > 0) { onAt(ids[index - 1]) }
            Text(stringResource(R.string.tray_position, (index + 1).toString(), ids.size.toString()), style = HqType.BodySm, color = Mts.InkMuted)
            OutlineButton(stringResource(R.string.tray_next), Modifier.weight(1f), enabled = index < ids.size - 1) { onAt(ids[index + 1]) }
        }
    }
}
