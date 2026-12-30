package example.hq.spike.ui.inbox

import example.hq.spike.ui.webhost.LocalOpenWeb
import example.hq.spike.ui.webhost.WebPage
import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.ui.kibiina.KibiinaWordsCard
import example.hq.spike.ui.secrets.SecretReceiptCard
import example.hq.spike.ui.secrets.SecretRequestCard
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.shell.rememberWords
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import example.hq.spike.ui.theme.asHeading

/** This many cards of what needs the owner show whole; the rest fold into one line. */
const val INBOX_CARDS = 2

/** "While you were away" never holds more lines than this; the rest are in the history. */
const val AWAY_LINES = 5

/**
 * The Inbox's first screen: what is stopped until the owner acts, then what happened while they were away. When nothing waits
 * it says so. The away lines are gone once the owner leaves, with nothing to mark as read.
 */
@Composable
internal fun InboxHome(ui: InboxUi, actions: InboxActions, onTakeLook: (InboxCard) -> Unit) {
    val mine = ui.mine
    val away = ui.away
    SeenOnLeave(away, actions)
    var showAll by rememberSaveable { mutableStateOf(false) }
    val w = rememberWords()
    val list = rememberLazyListState()
    example.hq.spike.ui.shell.ReselectEffect(example.hq.spike.ui.shell.Place.Inbox, list)
    val nothing = mine.isEmpty() && ui.secrets.isEmpty() && ui.secretReceipts.isEmpty() && ui.kibiina == null && ui.loaded && !ui.offline
    LazyColumn(Modifier.fillMaxSize().testTag("inbox-home"), state = list, contentPadding = PaddingValues(start = 16.dp, top = 8.dp, end = 16.dp, bottom = 24.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        ui.banner?.let { b -> item(key = "notif-banner") { NotifBanner(b, actions) } }
        if (nothing) {
            // Only promise a ring when a notification can reach the owner.
            item(key = "quiet") { NothingNeedsYou(rings = ui.banner == null) }
            // Approving or filing the last of them empties the list; what that tap did is still said.
            ui.batchNote?.let { note -> item(key = "batch-approve") { BatchApproveCard(emptyList(), ui.batchBusy, ui.offline, note) {} } }
            ui.handoffNote?.let { note -> item(key = "handoff-desk") { HandoffDeskCard(0, ui.handoffBusy, ui.offline, note) {} } }
        } else {
            item(key = "needs-head") { SectionHead(stringResource(R.string.inbox_tab_needs)) }
            val batch = BatchApprove.pick(mine)
            if (BatchApprove.offered(batch) || ui.batchNote != null) item(key = "batch-approve") { BatchApproveCard(batch, ui.batchBusy, ui.offline, ui.batchNote) { actions.onApproveLowRisk(batch) } }
            if (ui.handoffsSafe >= HandoffDesk.MIN || ui.handoffNote != null) item(key = "handoff-desk") { HandoffDeskCard(ui.handoffsSafe, ui.handoffBusy, ui.offline, ui.handoffNote, actions.onFileHandoffs) }
            if (!ui.loaded && mine.isEmpty() && !ui.offline) item(key = "skeleton") { example.hq.spike.ui.shell.SkeletonCards() }
            ui.kibiina?.let { words -> item(key = "kibiina-words") { KibiinaWordsCard(words, actions.onKibiinaShow, actions.onKibiinaDone) } }
            items(ui.secretReceipts, key = { "secret-receipt-${it.resolution.requestId}" }) { SecretReceiptCard(it.resolution) }
            items(ui.secrets, key = { "secret-${it.requestId}" }) { req -> SecretRequestCard(req, actions.onSecretFulfill, actions.onSecretCancel, actions.onSecretResolved) }
            if (ui.offline) item(key = "offline") { example.hq.spike.ui.shell.NotAnsweringLine(stringResource(if (mine.isEmpty()) R.string.inbox_needs_offline_none else R.string.inbox_needs_offline_last), actions.onRefresh, inset = 0.dp) }
            val shown = if (showAll) mine else mine.take(INBOX_CARDS)
            items(shown, key = { it.id }) { card -> NeedCard(card, ui.answering[card.id], ui.offline, actions, onTakeLook, ui.sandboxStarters) }
            if (mine.size > shown.size) item(key = "folded") {
                Box(Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(role = Role.Button) { showAll = true }, contentAlignment = Alignment.Center) {
                    Text(stringResource(R.string.needs_folded, mine.size - shown.size), style = HqType.BodySmBold, color = Mts.BrandBlue)
                }
            }
        }
        if (away.isNotEmpty()) {
            item(key = "away-head") { SectionHead(stringResource(R.string.away_card_title), ActivityWords.since(w, away)?.let { stringResource(R.string.activity_away_since, it) }) }
            items(away.take(AWAY_LINES), key = { "away-${it.id}" }) { AwayLine(it, actions) }
        }
        item(key = "history") {
            Box(Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(role = Role.Button) { actions.onTab(InboxTab.Updates) }, contentAlignment = Alignment.Center) {
                Text(stringResource(R.string.inbox_history_link), style = HqType.BodySm.copy(textDecoration = TextDecoration.Underline), color = Mts.InkMuted)
            }
        }
    }
}

/** A section's name with a note at the far end, which drops under the name when large text leaves no room beside it. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SectionHead(name: String, side: String? = null) {
    FlowRow(Modifier.fillMaxWidth().padding(top = 8.dp), horizontalArrangement = Arrangement.SpaceBetween, itemVerticalAlignment = Alignment.CenterVertically) {
        Text(name, style = HqType.BodyBold, color = Mts.Ink, modifier = Modifier.padding(end = 8.dp).asHeading())
        side?.let { Text(it, style = HqType.Caption, color = Mts.InkMuted, maxLines = 1) }
    }
}

@Composable
private fun NothingNeedsYou(rings: Boolean) {
    Column(Modifier.fillMaxWidth().padding(start = 24.dp, top = 40.dp, end = 24.dp, bottom = 24.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Box(Modifier.size(64.dp).drawBehind { drawCircle(Mts.BrandGreen, style = androidx.compose.ui.graphics.drawscope.Stroke(2.dp.toPx())) }, contentAlignment = Alignment.Center) {
            Icon(HqIcons.Check, null, Modifier.size(32.dp), tint = Mts.BrandGreen)
        }
        Text(stringResource(R.string.inbox_nothing_needs_title), style = HqType.H2, color = Mts.Ink, textAlign = TextAlign.Center, modifier = Modifier.asHeading())
        if (rings) Text(stringResource(R.string.inbox_nothing_needs_body), style = HqType.BodySm, color = Mts.InkMuted, textAlign = TextAlign.Center)
    }
}

/** One result: what happened, a line of detail, and a way in when there is something to open. A tap shows the rest of the detail. */
@Composable
private fun AwayLine(card: InboxCard, actions: InboxActions) {
    var open by rememberSaveable(card.id) { mutableStateOf(false) }
    val trouble = card.icon == CardIcon.Warning
    val openFile = openItemFile(card, actions)
    val openWeb = LocalOpenWeb.current
    val sent = card.sourceTask == InboxWords.SENT_SOURCE
    Row(
        Modifier.fillMaxWidth().heightIn(min = 56.dp)
            .drawBehind { drawLine(Mts.Hairline, Offset(0f, size.height), Offset(size.width, size.height), 1.dp.toPx()) }
            .then(if (card.body.isNotBlank()) Modifier.clickable(role = Role.Button) { open = !open } else Modifier)
            .padding(vertical = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(14.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(if (trouble) HqIcons.Warning else HqIcons.Check, null, Modifier.size(20.dp), tint = if (trouble) Mts.Amber else Mts.BrandGreen)
        Column(Modifier.weight(1f)) {
            Text(card.title, style = HqType.BodySm, color = Mts.Ink, maxLines = if (open) Int.MAX_VALUE else 2, overflow = TextOverflow.Ellipsis)
            if (card.body.isNotBlank()) Text(card.body, style = HqType.Caption, color = Mts.InkMuted, maxLines = if (open) Int.MAX_VALUE else 1, overflow = TextOverflow.Ellipsis)
        }
        val word = when {
            card.fileName != null -> stringResource(R.string.inbox_open_line)
            sent -> stringResource(R.string.send_see_copy)
            card.openLabel != null -> card.openLabel.ifBlank { stringResource(R.string.inbox_bring_back) }
            else -> null
        }
        word?.let {
            val open: () -> Unit = {
                when {
                    card.fileName != null -> openFile()
                    sent -> { actions.onRead(card); openWeb(WebPage.Send) }
                    else -> actions.onBringBack(card)
                }
            }
            Box(Modifier.heightIn(min = 48.dp).clickable(role = Role.Button, onClick = open).padding(start = 8.dp), contentAlignment = Alignment.Center) {
                Text(it, style = HqType.BodySmBold, color = Mts.BrandBlue)
            }
        }
    }
}

/**
 * Marks the away lines seen when the owner leaves this screen, so they are not said twice. A turn of the phone takes the
 * screen out of the composition too and must not count.
 */
@Composable
private fun SeenOnLeave(away: List<InboxCard>, actions: InboxActions) {
    val context = LocalContext.current
    val activity = remember(context) { generateSequence(context) { (it as? ContextWrapper)?.baseContext }.firstOrNull { it is Activity } as? Activity }
    val latest by rememberUpdatedState(away)
    DisposableEffect(Unit) { onDispose { if (activity?.isChangingConfigurations != true) actions.onSeen(latest) } }
}
