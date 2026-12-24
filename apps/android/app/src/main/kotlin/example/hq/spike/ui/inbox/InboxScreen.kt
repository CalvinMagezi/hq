package example.hq.spike.ui.inbox

import example.hq.spike.ui.shell.AttentionKind
import example.hq.spike.ui.shell.AttentionOrInline
import example.hq.spike.ui.shell.SnackbarRow
import example.hq.spike.ui.shell.rememberAttentionKey
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.SwipeToDismissBox
import androidx.compose.material3.SwipeToDismissBoxValue
import androidx.compose.material3.Text
import androidx.compose.material3.rememberSwipeToDismissBoxState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.key
import example.hq.spike.ui.secrets.SecretReceiptCard
import example.hq.spike.ui.secrets.SecretRequestCard
import example.hq.spike.ui.secrets.receiptsOfChat
import example.hq.spike.ui.secrets.secretsOfChat
import androidx.compose.runtime.remember
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.material3.TextButton
import androidx.compose.ui.res.stringResource
import example.hq.spike.LocalNotif
import example.hq.spike.NotifOrigin
import example.hq.spike.NoticeWords
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch
import example.hq.spike.R
import example.hq.spike.data.TopicRef
import example.hq.spike.data.SandboxGrantProfile
import example.hq.spike.ui.chat.blocks.IconAction
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.shell.consumeTouches
import example.hq.spike.ui.shell.pressClick
import example.hq.spike.ui.shell.pressFrame
import example.hq.spike.ui.shell.HideOverlays
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.asHeading
import example.hq.spike.ui.theme.Mts
import kotlinx.coroutines.delay

private val SmallText = HqType.Caption.copy(fontSize = 13.sp, lineHeight = 18.sp)
private const val LINE_MS = 4_000L
private const val BODY_LINES = 4
private const val QUOTE_LINES = 4
private const val UPDATE_BODY_LINES = 1
private const val LARGE_TEXT = 1.3f

private fun CardIcon.vector(): ImageVector = when (this) {
    CardIcon.Sparkle -> HqIcons.Spark
    CardIcon.Info -> HqIcons.Info
    CardIcon.Pause -> HqIcons.Pause
    CardIcon.Check -> HqIcons.Check
    CardIcon.Task -> HqIcons.Tasks
    CardIcon.Warning -> HqIcons.Warning
}

/**
 * The Inbox place: what needs the owner, what HQ reports, and what was decided. With [tasksPane] and [helpersPane] the sheet also
 * has a Tasks tab and a Helpers tab; without them it has the two it always had.
 */
@Composable
fun InboxScreen(
    ui: InboxUi, actions: InboxActions, onTakeLook: (InboxCard) -> Unit, onSeeAllowed: () -> Unit = {},
    tasksPane: (@Composable () -> Unit)? = null, helpersPane: (@Composable () -> Unit)? = null,
) {
    // A chip is a way of looking, not a place: it starts at All again each time the sheet opens.
    var filter by rememberSaveable { mutableStateOf(UpdateFilter.All) }
    val work = tasksPane != null && helpersPane != null
    Column(Modifier.fillMaxSize()) {
        PaneTabs(ui, actions.onTab, work)
        if (ui.tab.inActivity) ActivitySwitch(ui, actions.onTab)
        if (ui.tab == InboxTab.Updates) UpdateChips(ui.shownUpdates, filter) { filter = it }
        Box(Modifier.weight(1f).fillMaxWidth()) {
            when {
                ui.tab == InboxTab.Updates -> UpdatesFeed(ui, actions, filter)
                ui.tab == InboxTab.Done -> DoneFeed(ui, actions, onSeeAllowed)
                ui.tab == InboxTab.Tasks && work -> tasksPane?.invoke()
                ui.tab == InboxTab.Helpers && work -> helpersPane?.invoke()
                else -> NeedsFeed(ui, actions, onTakeLook)
            }
            ui.line?.let { Snack(it, actions, Modifier.align(Alignment.BottomCenter)) }
        }
    }
}

@Composable
private fun NeedsFeed(ui: InboxUi, actions: InboxActions, onTakeLook: (InboxCard) -> Unit) {
    val cards = ui.shownNeeds
    if (cards.isEmpty() && ui.secrets.isEmpty() && ui.secretReceipts.isEmpty() && ui.loaded && !ui.offline) {
        CaughtUp(ui, actions)
        return
    }
    val list = androidx.compose.foundation.lazy.rememberLazyListState()
    val state = rememberNeedsState()
    example.hq.spike.ui.shell.ReselectEffect(example.hq.spike.ui.shell.Place.Inbox, list)
    LazyColumn(Modifier.fillMaxSize(), state = list, contentPadding = PaddingValues(start = 16.dp, top = 12.dp, end = 16.dp, bottom = 24.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        ui.banner?.let { b -> item(key = "notif-banner") { NotifBanner(b, actions) } }
        val batch = BatchApprove.pick(cards)
        if (BatchApprove.offered(batch) || ui.batchNote != null) item(key = "batch-approve") { BatchApproveCard(batch, ui.batchBusy, ui.offline, ui.batchNote) { actions.onApproveLowRisk(batch) } }
        if (ui.handoffsSafe >= HandoffDesk.MIN || ui.handoffNote != null) item(key = "handoff-desk") { HandoffDeskCard(ui.handoffsSafe, ui.handoffBusy, ui.offline, ui.handoffNote, actions.onFileHandoffs) }
        if (!ui.loaded && cards.isEmpty() && !ui.offline) item(key = "skeleton") { example.hq.spike.ui.shell.SkeletonCards() }
        items(ui.secretReceipts, key = { "secret-receipt-${it.resolution.requestId}" }) { SecretReceiptCard(it.resolution) }
        items(ui.secrets, key = { "secret-${it.requestId}" }) { req -> SecretRequestCard(req, actions.onSecretFulfill, actions.onSecretCancel, actions.onSecretResolved) }
        if (ui.offline) item(key = "offline") { example.hq.spike.ui.shell.NotAnsweringLine(stringResource(if (cards.isEmpty()) R.string.inbox_needs_offline_none else R.string.inbox_needs_offline_last), actions.onRefresh, inset = 0.dp) }
        if (!NeedsLayout.grouped(cards)) {
            items(cards, key = { it.id }) { card -> NeedCard(card, ui.answering[card.id], ui.offline, actions, onTakeLook, ui.sandboxStarters) }
            return@LazyColumn
        }
        groupedNeeds(state, ui, cards, actions, onTakeLook)
    }
}

/** Decisions only the owner can make first (the oldest in full), then the helper requests folded into one row. */
private fun androidx.compose.foundation.lazy.LazyListScope.groupedNeeds(state: NeedsState, ui: InboxUi, cards: List<InboxCard>, actions: InboxActions, onTakeLook: (InboxCard) -> Unit) {
    val layout = NeedsLayout.of(cards, state.focus, state.showAll)
    if (ui.catchUp) item(key = "catch-up") { CatchUpCard(cards.size, NeedsLayout.oldHelpers(cards).size, cards.count { !it.fromHelpers }, actions) }
    layout.hero?.let { hero -> item(key = "hero-${hero.id}") { NeedCard(hero, ui.answering[hero.id], ui.offline, actions, onTakeLook, ui.sandboxStarters) } }
    items(layout.rows, key = { "row-${it.id}" }) { card -> NeedRow(card, onOpen = { state.focus = card.id }) }
    if (layout.folded > 0) item(key = "folded") { FoldedRow(layout.folded) { state.showAll = true } }
    if (layout.helpers.isNotEmpty()) {
        item(key = "helper-group") { HelperGroupRow(layout.helpers.size, NeedsLayout.oldHelpers(layout.helpers).isNotEmpty(), state.helpersOpen, onOpen = { state.helpersOpen = !state.helpersOpen }, onClear = actions.onClearHelpers) }
        if (state.helpersOpen) items(layout.helpers, key = { "helper-${it.id}" }) { card -> NeedCard(card, ui.answering[card.id], ui.offline, actions, onTakeLook, ui.sandboxStarters) }
    }
}

/** What the grouped Needs tab remembers while it is open: the row opened in place, whether every row shows, whether the helper group is open. */
private class NeedsState(focus: androidx.compose.runtime.MutableState<String?>, showAll: androidx.compose.runtime.MutableState<Boolean>, helpersOpen: androidx.compose.runtime.MutableState<Boolean>) {
    var focus by focus
    var showAll by showAll
    var helpersOpen by helpersOpen
}

@Composable
private fun rememberNeedsState() = NeedsState(
    androidx.compose.runtime.saveable.rememberSaveable { androidx.compose.runtime.mutableStateOf<String?>(null) },
    androidx.compose.runtime.saveable.rememberSaveable { androidx.compose.runtime.mutableStateOf(false) },
    androidx.compose.runtime.saveable.rememberSaveable { androidx.compose.runtime.mutableStateOf(false) },
)

/** The one card at the top while a pile of helper requests waits: clear the old ones, or look at the decisions. */
@Composable
private fun CatchUpCard(total: Int, old: Int, mine: Int, actions: InboxActions) {
    val shape = RoundedCornerShape(16.dp)
    Column(Modifier.fillMaxWidth().clip(shape).background(Mts.Surface100).border(1.dp, Mts.Hairline, shape).padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(pluralStringResource(R.plurals.inbox_catch_up_body, old, total, old), style = HqType.BodySm.copy(fontSize = 15.sp, lineHeight = 22.sp), color = Mts.Ink)
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            PrimaryButton(stringResource(R.string.inbox_catch_up_clear), Modifier.fillMaxWidth(), onClick = actions.onClearHelpers)
            if (mine > 0) example.hq.spike.ui.helpers.OutlineButton(stringResource(R.string.inbox_catch_up_show, mine), Modifier.fillMaxWidth(), onClick = actions.onShowOwner)
        }
    }
}

/** Which topic a request was raised in: beside HQ's main chat several may ask at once. */
@Composable
internal fun InTopicLine(topic: TopicRef, modifier: Modifier = Modifier) {
    Text(stringResource(R.string.topic_card_in, topic.name), style = SmallText, color = Mts.InkMuted, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = modifier)
}

/** A decision that is not the hero: who and what, how long ago, and a tap that opens it in place. */
@Composable
private fun NeedRow(card: InboxCard, onOpen: () -> Unit) {
    val shape = RoundedCornerShape(12.dp)
    Row(
        Modifier.fillMaxWidth().heightIn(min = 56.dp).clip(shape).background(Mts.Surface100).border(1.dp, Mts.Hairline, shape)
            .clickable(role = Role.Button, onClickLabel = stringResource(R.string.inbox_row_open), onClick = onOpen).padding(horizontal = 16.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(card.title, style = HqType.BodyBold, color = Mts.Ink, maxLines = 2, overflow = TextOverflow.Ellipsis)
            Text(listOf(card.where, InboxWords.ago(card.createdAt)).filter { it.isNotBlank() }.joinToString(" · "), style = SmallText, color = Mts.InkMuted, maxLines = 1)
            card.topic?.let { InTopicLine(it) }
        }
    }
}

@Composable
private fun FoldedRow(n: Int, onShow: () -> Unit) {
    Box(Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(role = Role.Button, onClick = onShow), contentAlignment = Alignment.Center) {
        Text(stringResource(R.string.needs_folded, n), style = HqType.BodySmBold, color = Mts.BrandBlue)
    }
}

/** The helper requests, folded: how many, with Open to list them and Clear to put them away (undoable). */
@Composable
private fun HelperGroupRow(n: Int, canClear: Boolean, open: Boolean, onOpen: () -> Unit, onClear: () -> Unit) {
    val shape = RoundedCornerShape(12.dp)
    Row(
        Modifier.fillMaxWidth().heightIn(min = 56.dp).clip(shape).background(Mts.Surface100).border(1.dp, Mts.Hairline, shape).padding(start = 16.dp, end = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(stringResource(R.string.inbox_helpers_group, n), style = HqType.BodyBold, color = Mts.Ink, modifier = Modifier.weight(1f))
        TextButton(stringResource(if (open) R.string.inbox_helpers_hide else R.string.inbox_helpers_open), onClick = onOpen)
        if (canClear) TextButton(stringResource(R.string.inbox_helpers_clear), onClick = onClear)
    }
}

/** A new sign-in's line: which device, when, and what to do if it was not you. */
@Composable
private fun signInBody(card: InboxCard): String {
    val device = card.deviceLabel ?: stringResource(R.string.new_signin_unknown)
    val clock = InboxWords.clock(card.createdAt)
    val time = if (InboxWords.sameDay(card.createdAt)) stringResource(R.string.new_signin_today, clock)
        else stringResource(R.string.new_signin_day, clock, InboxWords.dayLabel(card.createdAt))
    return stringResource(R.string.new_signin_body, device, time) + " " + stringResource(R.string.new_signin_advice)
}

/** The red question before a new sign-in's device is signed out. */
@Composable
fun SignOutAsk(ui: InboxUi, actions: InboxActions) {
    val card = ui.askSignOut ?: return
    val context = androidx.compose.ui.platform.LocalContext.current
    val name = card.deviceLabel ?: stringResource(R.string.new_signin_unknown)
    example.hq.spike.ui.shell.ConfirmDialog(example.hq.spike.ui.shell.ConfirmCopy.signOutDevice(context, name), { actions.onAskSignOut(null) }, actions.onSignOutConfirm, busy = ui.signingOut, error = ui.signOutError)
}

/** Most unattached ("Not from this chat") requests shown inline in a chat; the rest stay behind Needs you. */
const val OTHER_CHAT_LIMIT = 3

/**
 * The requests a chat is waiting on, shown in that chat above the composer with the same card and the same buttons as the
 * Inbox, so the owner answers where they asked. Answering here answers the Inbox item.
 */
@Composable
fun ChatNeeds(
    cards: List<InboxCard>,
    ui: InboxUi,
    actions: InboxActions,
    layerOpen: Boolean = example.hq.spike.ui.shell.LocalNeedsLayerOpen.current,
    resolved: List<Resolved> = emptyList(),
    otherCards: List<InboxCard> = emptyList(),
    threadId: String? = null,
    through: String? = null,
    streaming: Boolean = false,
    onMarkReviewed: (suspend (String, String) -> Unit)? = null,
    onRefreshThread: () -> Unit = {},
) {
    // While Needs you is open it holds the live secret card, so the thread keeps none: two entry cards for one secret would be two places to type it.
    val secrets = if (layerOpen) emptyList() else secretsOfChat(ui.secrets, threadId)
    val receipts = receiptsOfChat(ui.secretReceipts, threadId)
    if (cards.isEmpty() && otherCards.isEmpty() && resolved.isEmpty() && secrets.isEmpty() && receipts.isEmpty()) return
    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        for (r in receipts) SecretReceiptCard(r.resolution)
        for (req in secrets) key(req.requestId) { SecretRequestCard(req, actions.onSecretFulfill, actions.onSecretCancel, actions.onSecretResolved) }
        for (r in resolved) ResolvedStub(r)
        // While Needs you is open it holds the live buttons, so the thread keeps a stub: one answer to a request on the screen, never two.
        if (cards.isNotEmpty() && !layerOpen) Text(stringResource(R.string.chat_needs_ok_title), style = SmallText, color = Mts.InkMuted)
        for (card in cards) {
            if (layerOpen) WaitingStub(card) else NeedCard(card, ui.answering[card.id], ui.offline, actions, onTakeLook = { actions.onDetails(it) }, starters = ui.sandboxStarters, threadId = threadId, through = through, streaming = streaming, onMarkReviewed = onMarkReviewed, onRefreshThread = onRefreshThread)
        }
        if (otherCards.isNotEmpty()) {
            Text(stringResource(R.string.chat_approval_other_header), style = SmallText, color = Mts.InkMuted)
            for (card in otherCards) {
                // No "I checked this": the card is not from this chat, so this chat's replies are not what it read.
                if (layerOpen) WaitingStub(card) else NeedCard(card, ui.answering[card.id], ui.offline, actions, onTakeLook = { actions.onDetails(it) }, starters = ui.sandboxStarters, threadId = null, through = null, streaming = streaming, onMarkReviewed = null)
            }
        }
    }
}

/** Button shown on a tainted card or the latest tainted HQ reply to call POST /api/chat/threads/{id}/reviewed. */
@Composable
fun ReviewedSafeButton(
    threadId: String,
    through: String,
    onMarkReviewed: suspend (String, String) -> Unit,
    modifier: Modifier = Modifier,
    streaming: Boolean = false,
    onRefreshThread: () -> Unit = {},
) {
    val scope = androidx.compose.runtime.rememberCoroutineScope()
    var busy by remember(threadId) { mutableStateOf(false) }
    var doneThrough by remember(threadId) { mutableStateOf<String?>(null) }
    var error by remember(threadId) { mutableStateOf<String?>(null) }
    val changedMessage = stringResource(R.string.chat_reviewed_changed)
    if (streaming || through.isBlank() || doneThrough == through) return
    Column(modifier, verticalArrangement = Arrangement.spacedBy(4.dp)) {
        example.hq.spike.ui.helpers.OutlineButton(
            label = stringResource(R.string.chat_reviewed_safe),
            enabled = !busy,
        ) {
            if (busy) return@OutlineButton
            val tappedThrough = through
            busy = true
            error = null
            scope.launch {
                try {
                    onMarkReviewed(threadId, tappedThrough)
                    doneThrough = tappedThrough
                } catch (e: example.hq.spike.data.HqUnavailable) {
                    if (e.status == example.hq.spike.data.HqClient.HTTP_CONFLICT) {
                        onRefreshThread()
                        error = changedMessage
                    } else {
                        error = e.serverMessage?.ifBlank { null } ?: e.message?.ifBlank { null } ?: "Couldn't mark as reviewed."
                    }
                } catch (e: Exception) {
                    error = e.message?.ifBlank { null } ?: "Couldn't mark as reviewed."
                } finally {
                    busy = false
                }
            }
        }
        error?.let { Text(it, style = HqType.BodySm, color = Mts.Amber) }
    }
}

/** A request answered from this chat a moment ago: its title and the answer, where its card was. */
@Composable
private fun ResolvedStub(r: Resolved) {
    val shape = RoundedCornerShape(12.dp)
    val outcome = r.said?.takeIf { it.isNotBlank() } ?: stringResource(if (r.allowed) R.string.chat_approval_approved else R.string.chat_approval_denied)
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp).clip(shape).border(1.dp, Mts.Hairline, shape).padding(horizontal = 16.dp, vertical = 8.dp)
            .semantics { liveRegion = LiveRegionMode.Polite },
        horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(r.card.title, style = HqType.BodySm, color = Mts.InkMuted, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
        Text(outcome, style = HqType.BodySmBold, color = Mts.Ink, maxLines = 2, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
    }
}

/** A request that is waiting in the Needs you layer: its title under "Waiting in Needs you", with no button to press. */
@Composable
private fun WaitingStub(card: InboxCard) {
    val shape = RoundedCornerShape(12.dp)
    Row(
        Modifier.fillMaxWidth().heightIn(min = 56.dp).clip(shape).border(1.dp, Mts.Hairline, shape).padding(horizontal = 16.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(8.dp).background(Mts.Amber, CircleShape))
        Column(Modifier.weight(1f)) {
            Text(stringResource(R.string.chat_stub_waiting), style = SmallText, color = Mts.InkMuted, maxLines = 1)
            Text(card.title, style = HqType.BodyBold, color = Mts.Ink, maxLines = 2, overflow = TextOverflow.Ellipsis)
        }
    }
}

/** What an approval would send: who it goes to and the first two lines of the message, in place of the tool call. */
@Composable
internal fun MessageQuoteBox(quote: MessageQuote, modifier: Modifier = Modifier) {
    val shape = RoundedCornerShape(12.dp)
    Column(modifier.fillMaxWidth().clip(shape).background(Mts.Surface000).border(1.dp, Mts.Hairline, shape).padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        quote.to?.let { Text(stringResource(R.string.approval_quote_to, it), style = SmallText, color = Mts.InkMuted, maxLines = 1, overflow = TextOverflow.Ellipsis) }
        Text(stringResource(R.string.approval_quote_message, quote.shown), style = HqType.BodySm, color = Mts.Ink, maxLines = QUOTE_LINES, overflow = TextOverflow.Ellipsis)
    }
}

/** The facts of an approval, each whole: what the owner answers from the card. */
@Composable
internal fun SummaryBox(rows: List<example.hq.spike.data.HqClient.SummaryRow>, limit: Int = Int.MAX_VALUE) {
    val shape = RoundedCornerShape(12.dp)
    Column(Modifier.fillMaxWidth().clip(shape).background(Mts.Surface000).border(1.dp, Mts.Hairline, shape).padding(12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        for (row in rows.take(limit)) {
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(row.label, style = SmallText, color = Mts.InkMuted)
                // Sentences read as words; paths, commands and values keep a fixed-width face so nothing is misread.
                val style = if (row.label in PROSE_ROWS) HqType.BodySm else HqType.BodySm.copy(fontFamily = FontFamily.Monospace)
                Text(row.value, style = style, color = Mts.Ink)
            }
        }
        if (rows.size > limit) Text(stringResource(R.string.approval_more_facts, rows.size - limit), style = SmallText, color = Mts.InkMuted)
    }
}

/** The one line that says why a card is read before it is allowed: HQ's reason, else the old taint note. */
@Composable
internal fun ReadFirstNote(card: InboxCard) {
    when {
        card.readFirst == "outside_text" -> Text(stringResource(R.string.approval_read_outside), style = HqType.BodySm, color = Mts.Amber)
        card.readFirst == "long_request" -> Text(stringResource(R.string.approval_read_long), style = HqType.BodySm, color = Mts.Amber)
        card.tainted -> Text(stringResource(R.string.approval_tainted_note), style = HqType.BodySm, color = Mts.Amber)
    }
}

/** A closed card shows this many facts; the rest are on the details page. */
internal const val CARD_FACTS = 3

private val PROSE_ROWS = setOf("Helper", "Goal", "Mode", "Task")

/** Whether [card] needs an owner decision (as opposed to an update, silenced item, or fleet-handled helper request). */
private fun needsOwnerAnswer(card: InboxCard): Boolean =
    card.kind != CardKind.Update && !card.silenced && !card.fromHelpers

/**
 * The requests in [needs] that belong to the chat [threadId]: matched by the server's `chat` field when present,
 * falling back to approval threadId and watched sandbox-grants sessions for older servers. None while the chat has no id yet.
 */
fun needsOfChat(needs: List<InboxCard>, threadId: String?, sessionIds: Set<String> = emptySet()): List<InboxCard> =
    if (threadId == null) emptyList() else needs.filter { ofChat(it, threadId, sessionIds) && needsOwnerAnswer(it) }

/** Unattached owner-answer requests (`chat == null`, shown under "Not from this chat"), capped at [limit]. */
fun otherNeedsOfChat(needs: List<InboxCard>, limit: Int = OTHER_CHAT_LIMIT): List<InboxCard> =
    needs.filter { it.hasChat && it.chat == null && needsOwnerAnswer(it) }.take(limit)

/** The answers given a moment ago to requests of the chat [threadId], shown in place of their cards. */
fun resolvedOfChat(resolved: List<Resolved>, threadId: String?, sessionIds: Set<String> = emptySet()): List<Resolved> =
    if (threadId == null) emptyList() else resolved.filter { ofChat(it.card, threadId, sessionIds) }

private fun ofChat(card: InboxCard, threadId: String, sessionIds: Set<String>): Boolean =
    if (card.hasChat) card.chat == threadId
    else when (card.kind) {
        CardKind.Approval -> card.threadId == threadId
        CardKind.SandboxGrant -> card.sandboxGrant?.sessionId?.let { it in sessionIds } == true
        else -> false
    }

@Composable
internal fun NeedCard(
    card: InboxCard,
    answer: Answer?,
    offline: Boolean,
    actions: InboxActions,
    onTakeLook: (InboxCard) -> Unit,
    starters: List<SandboxGrantProfile> = emptyList(),
    threadId: String? = null,
    through: String? = null,
    streaming: Boolean = false,
    onMarkReviewed: (suspend (String, String) -> Unit)? = null,
    onRefreshThread: () -> Unit = {},
) {
    HideOverlays()
    val shape = RoundedCornerShape(16.dp)
    val waiting = card.kind == CardKind.HelperAsks
    Column(
        Modifier.fillMaxWidth().clip(shape).background(Mts.Surface100).border(1.dp, if (waiting) Mts.Amber else Mts.Hairline, shape)
            .clickable(role = Role.Button, onClickLabel = "Details") { actions.onDetails(card) }.padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
            Avatar(card.icon.vector())
            Column(Modifier.weight(1f)) {
                Text(card.title, style = HqType.BodyBold.copy(fontSize = 17.sp), color = Mts.Ink, maxLines = 2, overflow = TextOverflow.Ellipsis)
                Text(listOf(card.where, InboxWords.ago(card.createdAt)).filter { it.isNotBlank() }.joinToString(" · "), style = SmallText, color = Mts.InkMuted, maxLines = 1)
                // In the topic's own chat the bar above says it already.
                card.topic?.takeIf { threadId == null || card.chat != threadId }?.let { InTopicLine(it) }
            }
        }
        card.quote?.let { QuoteLine(it, card.createdAt) }
        if (card.kind == CardKind.SandboxGrant && card.sandboxGrant != null) {
            SandboxGrantBody(card.sandboxGrant)
        } else if (card.sends != null) {
            MessageQuoteBox(card.sends)
        } else if (card.summary.isNotEmpty()) {
            SummaryBox(card.summary, limit = CARD_FACTS)
            ReadFirstNote(card)
        } else {
            Text(if (card.kind == CardKind.SignIn) signInBody(card) else card.body, style = HqType.BodySm.copy(fontSize = 15.sp, lineHeight = 22.sp), color = Mts.Ink, maxLines = BODY_LINES, overflow = TextOverflow.Ellipsis)
            ReadFirstNote(card)
        }
        if (card.tainted && !streaming && threadId != null && !through.isNullOrBlank() && onMarkReviewed != null) {
            ReviewedSafeButton(threadId, through, onMarkReviewed, streaming = streaming, onRefreshThread = onRefreshThread)
        }
        (answer as? Answer.Failed)?.let { Text(it.reason, style = HqType.BodySm, color = Mts.Amber) }
        AnswerRow(card, answer, offline, actions, onTakeLook, starters = starters)
    }
}

@Composable
private fun SandboxGrantBody(grant: ParsedSandboxGrant) {
    val shape = RoundedCornerShape(12.dp)
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Column(
            Modifier.fillMaxWidth().clip(shape).background(Mts.Surface000).border(1.dp, Mts.Hairline, shape).padding(12.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Text(stringResource(SandboxGrantWords.modeRes(grant.capability)), style = SmallText, color = Mts.InkMuted)
            Text(grant.resource, style = HqType.BodySm.copy(fontFamily = FontFamily.Monospace), color = Mts.Ink)
        }
        grant.taskId?.takeIf { it.isNotBlank() }?.let { taskId ->
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(stringResource(R.string.grants_task_label), style = SmallText, color = Mts.InkMuted)
                Text(taskId, style = SmallText.copy(fontFamily = FontFamily.Monospace), color = Mts.Ink)
            }
        }
        if (grant.repo.isNotBlank()) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(stringResource(R.string.grants_repo_label), style = SmallText, color = Mts.InkMuted)
                Text(grant.repo, style = SmallText.copy(fontFamily = FontFamily.Monospace), color = Mts.Ink)
            }
        }
        Text(stringResource(R.string.grants_expires_day), style = SmallText, color = Mts.InkMuted)
        val clippedReason = SandboxGrantWords.clipReason(grant.helperReason)
        if (clippedReason.isNotEmpty()) {
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(stringResource(R.string.grants_helper_words), style = SmallText, color = Mts.InkMuted)
                Box(Modifier.fillMaxWidth().clip(shape).background(Mts.Surface000).border(1.dp, Mts.Hairline, shape).padding(12.dp)) {
                    Text(clippedReason, style = HqType.BodySm, color = Mts.InkMuted)
                }
            }
        }
    }
}

@Composable
private fun SandboxGrantActionsColumn(
    card: InboxCard,
    starters: List<SandboxGrantProfile>,
    sending: Boolean,
    offline: Boolean,
    actions: InboxActions,
) {
    val grant = card.sandboxGrant
    val enabled = !sending && !offline
    val loginFolder = grant != null && SandboxGrantWords.isLoginFolder(grant.capability, grant.resource)
    val starterName = grant?.suggestedStarter?.takeIf { !loginFolder && it.isNotBlank() && grant.repo.isNotBlank() }
    val starterProfile = starterName?.let { name -> starters.firstOrNull { it.name == name } }
    val resources = androidx.compose.ui.platform.LocalContext.current.resources

    PrimaryButton(
        label = stringResource(if (sending) R.string.approval_answering else R.string.grants_allow_once),
        modifier = Modifier.fillMaxWidth(),
        enabled = enabled,
        maxLines = Int.MAX_VALUE,
        busy = sending,
    ) { actions.onSandboxGrantAnswer(card, SandboxGrantAnswer.AllowOnce) }

    if (!loginFolder && !grant?.taskId.isNullOrBlank()) {
        example.hq.spike.ui.helpers.OutlineButton(
            label = stringResource(R.string.grants_allow_task),
            modifier = Modifier.fillMaxWidth(),
            enabled = enabled,
            maxLines = Int.MAX_VALUE,
        ) { actions.onSandboxGrantAnswer(card, SandboxGrantAnswer.AllowTask) }
    }

    if (loginFolder && !grant?.repo.isNullOrBlank()) {
        example.hq.spike.ui.helpers.OutlineButton(
            label = stringResource(R.string.grants_allow_login_repo),
            modifier = Modifier.fillMaxWidth(),
            enabled = enabled,
            maxLines = Int.MAX_VALUE,
        ) { actions.onSandboxGrantAnswer(card, SandboxGrantAnswer.AllowLoginRepo) }
    }

    if (!loginFolder && !grant?.repo.isNullOrBlank()) {
        example.hq.spike.ui.helpers.OutlineButton(
            label = stringResource(R.string.grants_allow_repo),
            modifier = Modifier.fillMaxWidth(),
            enabled = enabled,
            maxLines = Int.MAX_VALUE,
        ) { actions.onSandboxGrantAnswer(card, SandboxGrantAnswer.AllowRepo) }
    }

    if (starterName != null) {
        val buttonLabel = if (SandboxGrantWords.starterButtonRes(starterName) == R.string.grants_allow_starter_generic) {
            stringResource(R.string.grants_allow_starter_generic, starterName)
        } else {
            stringResource(SandboxGrantWords.starterButtonRes(starterName))
        }
        val starterDesc = SandboxGrantWords.starterDescriptionRes(starterName)?.let { stringResource(it) } ?: starterName
        val allowLines = starterProfile?.let { p -> SandboxGrantWords.profileAllowLines(p) { res, items -> resources.getString(res, items) } }.orEmpty()
        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
            example.hq.spike.ui.helpers.OutlineButton(
                label = buttonLabel,
                modifier = Modifier.fillMaxWidth(),
                enabled = enabled,
                maxLines = Int.MAX_VALUE,
            ) { actions.onSandboxGrantAnswer(card, SandboxGrantAnswer.AllowStarter(starterName)) }
            Column(Modifier.padding(start = 4.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(stringResource(R.string.grants_starter_includes, starterDesc), style = SmallText, color = Mts.InkMuted)
                for (line in allowLines) {
                    Text(line, style = SmallText.copy(fontFamily = FontFamily.Monospace), color = Mts.InkMuted)
                }
            }
        }
    }

    example.hq.spike.ui.helpers.OutlineButton(
        label = stringResource(R.string.grants_decline),
        modifier = Modifier.fillMaxWidth(),
        enabled = enabled,
        maxLines = Int.MAX_VALUE,
    ) { actions.onSandboxGrantAnswer(card, SandboxGrantAnswer.Decline) }
}

@Composable
private fun AnswerRow(card: InboxCard, answer: Answer?, offline: Boolean, actions: InboxActions, onTakeLook: (InboxCard) -> Unit, modifier: Modifier = Modifier, onDetailsPage: Boolean = false, starters: List<SandboxGrantProfile> = emptyList()) {
    val sending = answer == Answer.Sending
    if (card.kind == CardKind.Reminder) {
        ReminderAnswerRow(card, sending, offline, actions, modifier)
        return
    }
    // HQ's own question: its options and Other, never Allow. On the details page it sits in the scrolling body instead.
    if (card.kind == CardKind.Ask) {
        if (!onDetailsPage) AskAnswerRow(card, sending, offline, actions, modifier)
        return
    }
    val wholeSite = card.site?.takeIf { (card.canAllow || onDetailsPage) && card.offersWholeSite }
    Column(modifier, verticalArrangement = Arrangement.spacedBy(8.dp)) {
    wholeSite?.let { site -> example.hq.spike.ui.helpers.OutlineButton(stringResource(R.string.approval_allow_site, site), Modifier.fillMaxWidth(), enabled = !sending && !offline) { actions.onAllowSite(card) } }
    card.pattern?.takeIf { card.canAllow || onDetailsPage }?.let { kind -> example.hq.spike.ui.helpers.OutlineButton(stringResource(R.string.approval_allow_pattern, kind), Modifier.fillMaxWidth(), enabled = !sending && !offline) { actions.onAllowPattern(card) } }
    InboxWords.ruleDestination(card, onDetailsPage)?.let { destination ->
        example.hq.spike.ui.helpers.OutlineButton(stringResource(R.string.approval_allow_rule, destination), Modifier.fillMaxWidth(), enabled = !sending && !offline, maxLines = Int.MAX_VALUE) { actions.onAllowRule(card) }
        Text(stringResource(R.string.approval_rule_note), style = HqType.Caption, color = Mts.InkMuted)
    }
    val pair = card.kind != CardKind.SignIn && (card.canAllow || (onDetailsPage && card.kind == CardKind.Approval))
    if (card.kind == CardKind.SandboxGrant) {
        SandboxGrantActionsColumn(card, starters, sending, offline, actions)
    } else if (card.kind == CardKind.DeskCap || card.kind == CardKind.PausedHelper) {
        val no = stringResource(if (card.kind == CardKind.DeskCap) R.string.desk_cap_stop else R.string.paused_helper_stop)
        val yes = stringResource(if (card.kind == CardKind.DeskCap) R.string.desk_cap_raise else R.string.paused_helper_resume)
        // One button per line: "Stop the helper" and "Raise the cap" do not fit side by side at a large text size.
        example.hq.spike.ui.helpers.OutlineButton(no, Modifier.fillMaxWidth(), enabled = !sending && !offline, maxLines = Int.MAX_VALUE) { actions.onNotNow(card) }
        PrimaryButton(if (sending) stringResource(R.string.approval_answering) else yes, Modifier.fillMaxWidth(), enabled = !sending && !offline, maxLines = Int.MAX_VALUE, busy = sending) { actions.onAllow(card) }
    } else if (pair) {
        val losing = NoticeWords.losing(card)
        val allow = when {
            losing -> card.verb?.let { stringResource(R.string.approval_allow_verb, it) } ?: stringResource(R.string.inbox_allow)
            card.allowLabel == "Allow" -> stringResource(R.string.notice_action_allow_once)
            else -> card.allowLabel
        }
        AnswerPair(allow, enabled = !sending && !offline, sending = sending, losing = losing, onDecline = { actions.onNotNow(card) }, onAllow = { actions.onAllow(card) })
    } else
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
        if (card.kind == CardKind.SignIn) {
            // It was me answers it; Sign it out asks first, then signs the device out, which answers it too.
            example.hq.spike.ui.helpers.OutlineButton(stringResource(R.string.it_was_me), Modifier.weight(1f), enabled = !sending && !offline) { actions.onAllow(card) }
            DangerButton(stringResource(R.string.sign_it_out), Modifier.weight(1f), enabled = !sending && !offline) { actions.onAskSignOut(card) }
        } else if (card.kind == CardKind.TaskReview) {
            PrimaryButton(card.allowLabel, Modifier.weight(1f)) { onTakeLook(card) }
            TextButton(stringResource(R.string.notify_not_now), enabled = !sending && !offline) { actions.onNotNow(card) }
        } else if (card.kind == CardKind.Approval) {
            // Too long to approve from a card: it is read in full on the details page, which answers it.
            PrimaryButton(stringResource(R.string.approval_review_allow), Modifier.weight(1f), maxLines = 2) { actions.onDetails(card) }
        } else {
            PrimaryButton(card.allowLabel.ifBlank { stringResource(R.string.inbox_take_a_look) }, Modifier.weight(1f)) { onTakeLook(card) }
        }
    }
    // The whole request (HQ's words and the exact call) stays one tap away from a card answered inline.
    if (card.kind == CardKind.Approval && card.canAllow && !onDetailsPage) Box(Modifier.offset(x = -TextButtonInset)) { TextButton(stringResource(R.string.approval_details), enabled = !sending) { actions.onDetails(card) } }
    }
}

/** A reminder's ping: Done first, then the two snoozes. The clock is the phone's, which is where the owner is. */
@Composable
private fun ReminderAnswerRow(card: InboxCard, sending: Boolean, offline: Boolean, actions: InboxActions, modifier: Modifier = Modifier) {
    val now = remember { java.time.ZonedDateTime.now() }
    val tomorrow = example.hq.spike.ui.reminders.RemindersLogic.tomorrowMorning(now).toEpochSecond()
    val hour = now.plusMinutes(example.hq.spike.ui.reminders.RemindersLogic.SNOOZE_HOUR_MINUTES).toEpochSecond()
    Column(modifier, verticalArrangement = Arrangement.spacedBy(8.dp)) {
        card.fileName?.let { name -> FileButton(name, card, actions) }
        PrimaryButton(stringResource(R.string.reminders_mark_done), Modifier.fillMaxWidth(), enabled = !sending && !offline) { actions.onReminderDone(card) }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            example.hq.spike.ui.helpers.OutlineButton(stringResource(R.string.reminders_snooze_hour), Modifier.weight(1f), enabled = !sending && !offline, maxLines = 2) { actions.onReminderSnooze(card, hour) }
            example.hq.spike.ui.helpers.OutlineButton(stringResource(R.string.reminders_snooze_tomorrow), Modifier.weight(1f), enabled = !sending && !offline, maxLines = 2) { actions.onReminderSnooze(card, tomorrow) }
        }
    }
}

/** Opens the file an item hands over. The file is fetched in the app; its name is on this button only, never in a push. */
@Composable
private fun FileButton(name: String, card: InboxCard, actions: InboxActions) {
    val label = stringResource(R.string.chat_file_chip_open) + " · " + name
    Box(Modifier.heightIn(min = 48.dp).clickable(role = Role.Button, onClick = { actions.onOpenFile(card) }), contentAlignment = Alignment.CenterStart) {
        Text(label, style = HqType.BodySmBold, color = Mts.BrandBlue)
    }
}

@Composable
internal fun PrimaryButton(label: String, modifier: Modifier = Modifier, enabled: Boolean = true, maxLines: Int = 1, busy: Boolean = false, onClick: () -> Unit) {
    FilledPill(label, Mts.BrandGreen, Mts.OnGreen, modifier, enabled, maxLines, busy, onClick)
}

/** The one red button: it answers yes to a request that deletes or loses something. */
@Composable
internal fun DangerButton(label: String, modifier: Modifier = Modifier, enabled: Boolean = true, maxLines: Int = 1, busy: Boolean = false, onClick: () -> Unit) {
    FilledPill(label, Mts.Danger, Mts.OnDanger, modifier, enabled, maxLines, busy, onClick)
}

/**
 * The filled answer button. It shrinks and dims while the finger is on it, makes a firm tick when tapped, and while its answer is
 * on the way ([busy]) it keeps its colour, shows a small spinner and ignores taps, so a tap always shows that it was heard. One that
 * cannot be used is grey, never the green of a button that works.
 */
@Composable
private fun FilledPill(label: String, fill: Color, onFill: Color, modifier: Modifier, enabled: Boolean, maxLines: Int, busy: Boolean, onClick: () -> Unit) {
    val press = example.hq.spike.ui.shell.rememberPress()
    val live = enabled && !busy
    Box(
        modifier.heightIn(min = 48.dp).pressFrame(press, live).clip(CircleShape).background(if (enabled || busy) fill else Mts.Surface200)
            .pressClick(press, live, example.hq.spike.ui.shell.Haptic.Confirm, onClick = onClick).padding(horizontal = 16.dp, vertical = 8.dp),
        contentAlignment = Alignment.Center,
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            if (busy) example.hq.spike.ui.chat.Spinner(16, onFill)
            Text(label, style = HqType.BodySmBold, color = if (enabled || busy) onFill else Mts.InkMuted, maxLines = maxLines, textAlign = androidx.compose.ui.text.style.TextAlign.Center)
        }
    }
}

/** Shown on the Needs tab while notifications cannot reach the owner, with Turn on and a seven-day Not now. */
@Composable
internal fun NotifBanner(banner: InboxBanner, actions: InboxActions) {
    // Drawn in place, but only while the shell's one banner slot is free of anything that outranks it (a connection problem).
    example.hq.spike.ui.shell.AttentionGate(example.hq.spike.ui.shell.AttentionKind.NotificationsBlocked, "notifications") { NotifBannerCard(banner, actions) }
}

@Composable
private fun NotifBannerCard(banner: InboxBanner, actions: InboxActions) {
    val notif = LocalNotif.current
    val shape = RoundedCornerShape(16.dp)
    Column(
        Modifier.fillMaxWidth().clip(shape).background(Mts.Surface100).border(1.dp, Mts.Amber, shape).padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            if (banner.waited > 0) pluralStringResource(R.plurals.banner_waited, banner.waited, banner.waited) else stringResource(R.string.banner_none_yet),
            style = HqType.BodySm, color = Mts.Ink,
        )
        if (banner.server > 0) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(pluralStringResource(R.plurals.banner_server_waiting, banner.server, banner.server), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.weight(1f))
                TextButton(stringResource(R.string.banner_open), onClick = actions.onServerOpen)
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            PrimaryButton(stringResource(R.string.notify_turn_on), Modifier.weight(1f)) { notif?.turnOn(NotifOrigin.Later) }
            TextButton(stringResource(R.string.notify_not_now), onClick = actions.onBannerNotNow)
        }
    }
}

/** The room each side of a text button's word. One that starts a line steps back by it, so its word lines up with the text above. */
private val TextButtonInset = 12.dp

@Composable
internal fun TextButton(label: String, enabled: Boolean = true, onClick: () -> Unit) {
    val press = example.hq.spike.ui.shell.rememberPress()
    Box(Modifier.heightIn(min = 48.dp).pressFrame(press, enabled).clip(CircleShape).alpha(if (enabled) 1f else 0.5f).pressClick(press, enabled, onClick = onClick).padding(horizontal = TextButtonInset), contentAlignment = Alignment.Center) {
        Text(label, style = HqType.BodySmBold, color = Mts.InkMuted, maxLines = 1)
    }
}

@Composable
private fun Avatar(icon: ImageVector) {
    Box(Modifier.size(40.dp).background(Mts.Surface200, CircleShape), contentAlignment = Alignment.Center) { Icon(icon, null, Modifier.size(22.dp), tint = Mts.Ink) }
}

/** Nothing waits on the owner: a check, when it was last looked, and what was decided today. */
@Composable
private fun CaughtUp(ui: InboxUi, actions: InboxActions) {
    val today = ActivityWords.decided(ui.done).filter { InboxWords.sameDay(it.createdAt) }
    LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(start = 16.dp, end = 16.dp, bottom = 24.dp)) {
        ui.banner?.let { b -> item(key = "notif-banner") { Box(Modifier.padding(top = 12.dp)) { NotifBanner(b, actions) } } }
        item {
            Column(Modifier.fillMaxWidth().padding(start = 24.dp, top = 48.dp, end = 24.dp, bottom = 28.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Box(Modifier.size(64.dp).background(Mts.Surface200, CircleShape), contentAlignment = Alignment.Center) { Icon(HqIcons.Check, null, Modifier.size(32.dp), tint = Mts.BrandGreen) }
                Text(stringResource(R.string.inbox_you_re_all_caught), style = HqType.H2, color = Mts.Ink, textAlign = TextAlign.Center)
                Text(
                    if (ui.checkedAt.isNotBlank()) stringResource(R.string.inbox_caught_up_body, ui.checkedAt) else stringResource(R.string.lanes_next_clear),
                    style = HqType.BodySm, color = Mts.InkMuted, textAlign = TextAlign.Center,
                )
            }
        }
        if (today.isNotEmpty()) {
            item { Text(stringResource(R.string.inbox_decided_today).uppercase(), style = HqType.Group.copy(letterSpacing = 0.06.em), color = Mts.InkMuted, modifier = Modifier.asHeading().padding(bottom = 6.dp)) }
            item { DoneList(today, actions, ui.restoring) }
        }
    }
}

@Composable
internal fun DoneList(entries: List<DoneEntry>, actions: InboxActions, restoring: Set<String> = emptySet()) {
    val shape = RoundedCornerShape(12.dp)
    Column(Modifier.fillMaxWidth().clip(shape).background(Mts.Surface100)) {
        entries.forEachIndexed { i, e ->
            Row(Modifier.fillMaxWidth().heightIn(min = 64.dp).drawBehind { if (i > 0) drawLine(Mts.Hairline, Offset(0f, 0f), Offset(size.width, 0f), 1.dp.toPx()) }.padding(horizontal = 16.dp, vertical = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.Center) {
                    Text(e.title, style = HqType.BodyBold, color = Mts.Ink, maxLines = 2, overflow = TextOverflow.Ellipsis)
                    Text(if (e.expired) stringResource(R.string.inbox_no_longer_waiting) + " · " + InboxWords.clock(e.createdAt) else InboxWords.clock(e.createdAt), style = HqType.BodySm, color = Mts.InkMuted)
                }
                if (e.expired) example.hq.spike.ui.helpers.OutlineButton(stringResource(R.string.inbox_restore), enabled = e.id !in restoring) { actions.onRestore(e) }
            }
        }
    }
}

@Composable
private fun UpdatesFeed(ui: InboxUi, actions: InboxActions, filter: UpdateFilter = UpdateFilter.All) {
    val rows = UpdateKinds.shown(ui.shownUpdates, filter)
    LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 24.dp)) {
        // Mark all and Clear all act on every update, whichever chip is on, so they show while there is any update at all.
        if (ui.shownUpdates.isNotEmpty()) item {
            // Two lines at large text, each phrase whole, instead of one phrase broken beside the other.
            androidx.compose.foundation.layout.FlowRow(Modifier.fillMaxWidth().padding(horizontal = 4.dp), horizontalArrangement = Arrangement.End) {
                if (ui.unreadUpdates.isNotEmpty()) Box(Modifier.heightIn(min = 48.dp).clickable(role = Role.Button, onClick = actions.onReadAll).padding(horizontal = 12.dp), contentAlignment = Alignment.Center) { Text(stringResource(R.string.inbox_read_all), style = HqType.BodySmBold, color = Mts.BrandBlue) }
                Box(Modifier.heightIn(min = 48.dp).clickable(role = Role.Button, onClick = actions.onClearAll).padding(horizontal = 12.dp), contentAlignment = Alignment.Center) { Text(stringResource(R.string.inbox_clear_all_updates), style = HqType.BodySmBold, color = Mts.BrandBlue) }
            }
        }
        if (ui.unanswered) item(key = "unanswered") { example.hq.spike.ui.shell.NotAnsweringLine(stringResource(R.string.inbox_tab_offline_line), actions.onRefresh) }
        else if (rows.isEmpty() && ui.loaded) item { Text(stringResource(R.string.inbox_no_updates), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(16.dp)) }
        val groups = rows.groupBy { InboxWords.dayLabel(it.createdAt) }
        groups.forEach { (label, group) ->
            item(key = "g-$label") { Text(label.uppercase(), style = HqType.Group.copy(letterSpacing = 0.06.em), color = Mts.InkMuted, modifier = Modifier.asHeading().padding(start = 16.dp, top = 8.dp, end = 16.dp, bottom = 8.dp)) }
            items(group, key = { it.id }) { UpdateRow(it, actions) }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun UpdateRow(card: InboxCard, actions: InboxActions) {
    var open by androidx.compose.runtime.saveable.rememberSaveable(card.id) { androidx.compose.runtime.mutableStateOf(false) }
    // One line holds only two or three words at large text, which says nothing.
    val largeText = androidx.compose.ui.platform.LocalConfiguration.current.fontScale >= LARGE_TEXT
    var clipped by androidx.compose.runtime.saveable.rememberSaveable(card.id) { androidx.compose.runtime.mutableStateOf(false) }
    val swipe = rememberSwipeToDismissBoxState(confirmValueChange = { (it == SwipeToDismissBoxValue.EndToStart).also { clear -> if (clear) actions.onClear(card) } })
    SwipeToDismissBox(
        swipe, enableDismissFromStartToEnd = false,
        backgroundContent = {
            if (swipe.dismissDirection == SwipeToDismissBoxValue.EndToStart) {
                Box(Modifier.fillMaxSize().background(Mts.BrandIndigo), contentAlignment = Alignment.CenterEnd) {
                    Column(Modifier.width(104.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        Icon(HqIcons.Archive, null, Modifier.size(24.dp), tint = Mts.Ink)
                        Text(stringResource(R.string.inbox_clear), style = HqType.NavLabel, color = Mts.Ink)
                    }
                }
            }
        },
    ) {
        // One row per event: the title and one line of what happened, opened in place for the rest (a digest opens to its helpers).
        val expandedWord = stringResource(if (open) R.string.inbox_update_expanded else R.string.inbox_update_collapsed)
        val more = UpdateRows.expandable(card.body, clipped)
        LaunchedEffect(open) { if (open) actions.onRead(card) }
        Row(
            Modifier.fillMaxWidth().background(Mts.Surface000).drawBehind { drawLine(Mts.Hairline, Offset(0f, size.height), Offset(size.width, size.height), 1.dp.toPx()) }
                .then(if (more) Modifier.semantics { stateDescription = expandedWord }.clickable(role = Role.Button, onClickLabel = stringResource(if (open) R.string.inbox_digest_hide else R.string.inbox_digest_show)) { open = !open } else Modifier)
                .padding(horizontal = 16.dp, vertical = 14.dp),
            horizontalArrangement = Arrangement.spacedBy(14.dp), verticalAlignment = Alignment.Top,
        ) {
            Box {
                Avatar(card.icon.vector())
                if (card.read == false) Box(Modifier.align(Alignment.TopEnd).size(10.dp).background(Mts.BrandGreen, CircleShape).border(2.dp, Mts.Surface000, CircleShape).testTag("unread-dot"))
            }
            Column(Modifier.weight(1f)) {
                Text(card.title, style = HqType.BodyBold, color = Mts.Ink)
                if (card.body.isNotBlank()) Text(card.body, style = HqType.BodySm, color = Mts.InkMuted, maxLines = if (open) Int.MAX_VALUE else if (largeText) UPDATE_BODY_LINES + 1 else UPDATE_BODY_LINES, overflow = TextOverflow.Ellipsis, onTextLayout = { if (!open && it.hasVisualOverflow) clipped = true })
                card.fileName?.let { name -> FileButton(name, card, actions) }
                card.openLabel?.let { label ->
                    val word = label.ifBlank { stringResource(R.string.inbox_bring_back) }
                    val named = stringResource(R.string.inbox_bring_back_named, word, card.title)
                    Box(Modifier.heightIn(min = 48.dp).clickable(role = Role.Button, onClick = { actions.onBringBack(card) }).semantics { contentDescription = named }, contentAlignment = Alignment.CenterStart) {
                        Text(word, style = HqType.BodySmBold, color = Mts.BrandBlue)
                    }
                }
            }
            Text(InboxWords.clock(card.createdAt), style = HqType.Caption.copy(lineHeight = 20.sp), color = Mts.InkMuted)
        }
    }
}

@Composable
private fun Snack(line: InboxLine, actions: InboxActions, modifier: Modifier) {
    AttentionOrInline(if (line.action != null) AttentionKind.UndoSnackbar else AttentionKind.Snackbar, rememberAttentionKey(), modifier, actions.onDismissLine, restartOn = line) { m -> SnackbarRow(line.text, line.action, actions.onUndo, m) }
}

/** A question on its own page: what is asked, what each answer does, who asked and when, and the answers at the foot. */
@Composable
fun InboxDetails(card: InboxCard, answer: Answer?, offline: Boolean, actions: InboxActions, starters: List<SandboxGrantProfile> = emptyList(), onTopic: (TopicRef) -> Unit = {}, onTakeLook: (InboxCard) -> Unit = { actions.onDetails(null) }) {
    BackHandler { actions.onDetails(null) }
    HideOverlays()
    Column(Modifier.fillMaxSize().background(Mts.Surface000).consumeTouches().statusBarsPadding().navigationBarsPadding()) {
        Row(Modifier.fillMaxWidth().heightIn(min = 64.dp).padding(start = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            IconAction(HqIcons.ArrowBack, "Back", iconSize = 24.dp) { actions.onDetails(null) }
            Text(stringResource(R.string.inbox_details), style = HqType.BodyBold, color = Mts.Ink, modifier = Modifier.padding(start = 4.dp))
        }
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(start = 16.dp, top = 8.dp, end = 16.dp, bottom = 16.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            Text(card.title, style = HqType.H2.copy(fontSize = 26.sp, lineHeight = 32.sp), color = Mts.Ink)
            card.topic?.let { topic ->
                Box(Modifier.heightIn(min = 48.dp).clickable(role = Role.Button) { onTopic(topic) }, contentAlignment = Alignment.CenterStart) {
                    Text(stringResource(R.string.topic_card_in, topic.name), style = HqType.BodySmBold, color = Mts.BrandBlue)
                }
            }
            card.quote?.let { QuoteLine(it, card.createdAt) }
            // A card with facts shows them first, each whole; the raw call is tucked away under "Show the exact request".
            if (card.summary.isNotEmpty()) {
                SummaryBox(card.summary)
                if (card.tainted) Text(stringResource(R.string.approval_tainted_note), style = HqType.BodySm, color = Mts.Amber)
                if (card.tool != null) Text(stringResource(R.string.approval_in_words), style = HqType.BodySmBold, color = Mts.Ink)
            } else {
                card.tool?.let { tool ->
                    RawRequest(tool, card.toolArgs, open = true)
                    Text(stringResource(R.string.approval_in_words), style = HqType.BodySmBold, color = Mts.Ink)
                }
            }
            if (card.kind == CardKind.SandboxGrant && card.sandboxGrant != null) {
                SandboxGrantBody(card.sandboxGrant)
            } else {
                Text(if (card.kind == CardKind.SignIn) signInBody(card) else card.fullBody.ifEmpty { card.body }, style = HqType.Body, color = Mts.InkMuted)
            }
            if (card.summary.isNotEmpty()) card.tool?.let { RawRequest(it, card.toolArgs, open = false) }
            card.fileName?.let { name -> FileButton(name, card, actions) }
            if (card.kind == CardKind.Ask) AskAnswerRow(card, answer == Answer.Sending, offline, actions)
            if (card.canAllow || card.kind == CardKind.Approval) {
                Outcome(HqIcons.Check, Mts.BrandBlue, stringResource(R.string.helpers_if_you_allow), stringResource(R.string.inbox_if_allowed))
                Outcome(HqIcons.Close, Mts.InkMuted, stringResource(R.string.helpers_if_you_say_not_now), stringResource(R.string.inbox_if_declined))
            }
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                KeyValue(stringResource(R.string.inbox_d_asked_by), card.asked)
                KeyValue(stringResource(R.string.inbox_d_when), InboxWords.clock(card.createdAt).let { if (it.isBlank()) InboxWords.ago(card.createdAt) else if (InboxWords.sameDay(card.createdAt)) stringResource(R.string.new_signin_today, it) else it })
            }
        }
        Column(Modifier.fillMaxWidth().background(Mts.Surface100).drawBehind { drawLine(Mts.Hairline, Offset.Zero, Offset(size.width, 0f), 1.dp.toPx()) }.padding(start = 16.dp, top = 12.dp, end = 16.dp, bottom = 24.dp)) {
            (answer as? Answer.Failed)?.let { Text(it.reason, style = HqType.BodySm, color = Mts.Amber, modifier = Modifier.padding(bottom = 8.dp)) }
            AnswerRow(card, answer, offline, actions, onTakeLook = onTakeLook, onDetailsPage = true, starters = starters)
        }
    }
}

/** The tool call exactly as it will run. Open on its own when there is nothing else to read, otherwise a collapsed disclosure. */
@Composable
private fun RawRequest(tool: String, args: String?, open: Boolean) {
    var shown by rememberSaveable(tool, args) { mutableStateOf(open) }
    val shape = RoundedCornerShape(12.dp)
    Column(Modifier.fillMaxWidth().clip(shape).background(Mts.Surface100).border(1.dp, Mts.Hairline, shape), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        if (open) {
            Text(stringResource(R.string.approval_quote_inbox), style = HqType.BodySmBold, color = Mts.Ink, modifier = Modifier.padding(start = 16.dp, top = 16.dp, end = 16.dp))
        } else {
            Row(
                Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(role = Role.Button, onClickLabel = if (shown) "Hide" else "Show") { shown = !shown }.padding(horizontal = 16.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(stringResource(R.string.approval_show_call), style = HqType.BodySmBold, color = Mts.BrandBlue, modifier = Modifier.weight(1f))
                Text(if (shown) "−" else "+", style = HqType.BodySmBold, color = Mts.InkMuted)
            }
        }
        if (shown) {
            Column(Modifier.padding(start = 16.dp, end = 16.dp, bottom = 16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(tool, style = HqType.BodySm.copy(fontFamily = FontFamily.Monospace), color = Mts.Ink)
                args?.let { Text(it, style = HqType.BodySm.copy(fontFamily = FontFamily.Monospace), color = Mts.Ink) }
            }
        }
    }
}

@Composable
private fun Outcome(icon: ImageVector, tint: androidx.compose.ui.graphics.Color, head: String, body: String) {
    val shape = RoundedCornerShape(12.dp)
    Row(Modifier.fillMaxWidth().clip(shape).background(Mts.Surface100).border(1.dp, Mts.Hairline, shape).padding(16.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Icon(icon, null, Modifier.size(22.dp), tint = tint)
        Column { Text(head, style = HqType.BodySmBold, color = Mts.Ink); Text(body, style = HqType.BodySm, color = Mts.InkMuted) }
    }
}

@Composable
private fun KeyValue(key: String, value: String) {
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(key, style = HqType.BodySmBold, color = Mts.Ink, modifier = Modifier.width(with(androidx.compose.ui.platform.LocalDensity.current) { 90.dp * fontScale.coerceAtMost(1.5f) }))
        Text(value, style = HqType.BodySm, color = Mts.InkMuted)
    }
}

/** What the owner said, as the question behind an approval, with the time it was asked (B18). */
@Composable
private fun QuoteLine(quote: String, createdAt: String) {
    val time = InboxWords.clock(createdAt)
    Text(listOf(stringResource(R.string.chat_spoken_quote, quote), time).filter { it.isNotBlank() }.joinToString(" · "), style = HqType.BodySm, color = Mts.InkMuted)
}

/** After the OK: what happens next, and one button that asks HQ to finish in the same chat. */
@Composable
fun AllowedPage(allowed: Allowed, actions: InboxActions, onOpenChat: (String) -> Unit) {
    BackHandler(onBack = actions.onAllowedDone)
    val card = allowed.card
    Column(Modifier.fillMaxSize().background(Mts.Surface000).consumeTouches().statusBarsPadding().navigationBarsPadding()) {
        Row(Modifier.fillMaxWidth().heightIn(min = 64.dp).padding(start = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            IconAction(HqIcons.ArrowBack, "Back", iconSize = 24.dp, onClick = actions.onAllowedDone)
        }
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
            Text(stringResource(R.string.chat_approval_allowed_at, allowed.at), style = HqType.H2.copy(fontSize = 26.sp, lineHeight = 32.sp), color = Mts.Ink)
            Text(stringResource(R.string.chat_approval_can_finish), style = HqType.BodyBold, color = Mts.Ink)
            card.quote?.let { QuoteLine(it, card.createdAt) }
            Text(stringResource(R.string.chat_approval_stopped), style = HqType.Body, color = Mts.InkMuted)
        }
        Row(Modifier.fillMaxWidth().background(Mts.Surface100).padding(start = 16.dp, top = 12.dp, end = 16.dp, bottom = 24.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            card.threadId?.let { id -> TextButton({ onOpenChat(id) }, Modifier.weight(1f).heightIn(min = 48.dp)) { Text(stringResource(R.string.voice_open_chat), style = HqType.BodyBold, color = Mts.Ink) } }
            TextButton({ actions.onKeepGoing(allowed) }, Modifier.weight(1f).heightIn(min = 48.dp), enabled = !allowed.sent) { Text(stringResource(R.string.chat_keep_going), style = HqType.BodyBold, color = Mts.Ink) }
        }
    }
}
