package example.hq.spike.ui.shell

import androidx.annotation.StringRes
import androidx.activity.compose.BackHandler
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.ui.usage.UsageLine
import example.hq.spike.ui.usage.ChipTarget
import androidx.compose.ui.unit.sp
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.platform.testTag
import example.hq.spike.data.Connection
import example.hq.spike.data.ConnectionTone
import example.hq.spike.data.ConnectionWords
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.asHeading
import example.hq.spike.ui.theme.Mts
import example.hq.spike.ui.theme.sideSafe

/**
 * Every place the shell can show. Four are on the bar, left to right: Vault, Chat, Topics and Inbox. The Inbox holds what is
 * stopped until the owner acts and what happened while they were away, so the Chat carries neither. Tasks and Helpers are
 * where HQ and its agents work: they keep their pages and open from an Inbox item, a chat card, search, a link or Settings,
 * never from the bar.
 */
enum class Place(@StringRes val label: Int, val icon: ImageVector?, val onBar: Boolean = true) {
    Notes(R.string.place_notes, HqIcons.Notes),
    Tasks(R.string.place_tasks, HqIcons.Tasks, onBar = false),
    Chat(R.string.place_chat, null),
    Topics(R.string.place_topics, HqIcons.Topic),
    Helpers(R.string.place_helpers, HqIcons.Helpers, onBar = false),
    Inbox(R.string.place_inbox, HqIcons.Tray),
    ;

    companion object {
        /** The bar's places, in order. */
        val bar: List<Place> get() = Place.entries.filter { it.onBar }
    }
}

/** The slim bar: one 56 dp row under a 1 dp line, with the navigation inset below it. */
private val SlimBarHeight = 56.dp
private val SlimBarLine = 1.dp
private val TopBarHeight = 64.dp
private val TouchTarget = 48.dp
private val ChatMark = 28.dp

/**
 * The same two bars on every main screen. Each place keeps where the user was; Back from any other
 * place goes to Chat, and Back from Chat leaves the app. The bottom bar steps aside while the keyboard is up.
 */
/** Lets a screen or an overlay send the shell to another place, such as a note card going to Vault. */
/** Opens the one search where a pill, a magnifier or a missing note asks to start. */
val LocalOpenSearch = staticCompositionLocalOf<(example.hq.spike.ui.search.SearchStart) -> Unit> { {} }

val LocalGoTo = staticCompositionLocalOf<(Place) -> Unit> { {} }

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun HqShell(
    startAt: Place = Place.Chat,
    /** How many things are stopped until the person acts: the number on the Inbox tab. Nothing else is counted. */
    needs: Int = 0,
    /** Something happened that the person has not seen: a small dot on the Inbox tab when nothing needs them. */
    awayDot: Boolean = false,
    /** The usage line the Chat head shows while HQ is connected; null until the server has said, then the head keeps the model name. */
    usage: UsageLine? = null,
    /** A tap on the usage line opens the usage sheet; [UsageLine.target] says which page the line speaks for. */
    onUsage: (ChipTarget) -> Unit = {},
    /** Opens Spending from the More menu under 360 dp; null leaves the row out. It also stays out while HQ is not connected. */
    onSpending: (() -> Unit)? = null,
    /** What the More menu says beside Spending, such as "$12.40 left"; null when HQ has none to say. */
    spendingHint: String? = null,
    status: Connection = Connection.Connected,
    /** The line under the bar while HQ is not Connected (the offline strip); null when there is none. */
    strip: @Composable (Place) -> Unit = {},
    onSearch: () -> Unit = {},
    onOpenSearch: (example.hq.spike.ui.search.SearchStart) -> Unit = {},
    onSettings: () -> Unit = {},
    /** The status line is one button that opens the Connection sheet. */
    onStatus: () -> Unit = {},
    /** What a place adds to the bar: a line in front of the status ("43 active") and buttons between search and settings. */
    subline: (Place) -> String? = { null },
    topActions: @Composable (Place) -> Unit = {},
    updateDot: Boolean = false,
    /** A quiet dot on the Notes place when HQ filed something new; data comes later. */
    notesDot: Boolean = false,
    /** HQ is at work in a topic: the dot on the Topics tab. */
    topicsDot: Boolean = false,
    /** How many topics have an answer the owner has not looked at: the number on the Topics tab, in place of the dot. */
    topicsUnread: Int = 0,
    /** A topic's own chat is what the Topics place shows, so the Chat's head and cards belong there too. */
    topicOpen: Boolean = false,
    /** The person moves to a place by a tab, Back or a button (not a link), before it shows. A second tap on the open tab says so too. */
    onGo: (Place) -> Unit = {},
    /** A tab of the bar was tapped; [reselected] when it was the place already on screen. Only a tap, never a move the app makes itself. */
    onTab: (place: Place, reselected: Boolean) -> Unit = { _, _ -> },
    attention: AttentionBudget = remember { AttentionBudget() },
    request: Place? = null,
    onRequestHandled: () -> Unit = {},
    aboveBar: @Composable BoxScope.(Place) -> Unit = {},
    overlay: @Composable () -> Unit = {},
    /** What holds work up, as a strip over whatever is on screen; null when nothing does. */
    tray: (@Composable () -> Unit)? = null,
    /** True while a full-screen page hides the Chat, whose own cards are then out of sight. */
    trayCovered: Boolean = false,
    content: @Composable (Place) -> Unit,
) {
    var current by rememberSaveable { mutableStateOf(startAt) }
    LaunchedEffect(request) { if (request != null) { current = request; onRequestHandled() } }
    val go: (Place) -> Unit = { onGo(it); current = it }
    BackHandler(enabled = current != Place.Chat) { go(Place.Chat) }
    val inChat = current == Place.Chat || (current == Place.Topics && topicOpen)
    val narrow = ChatHead.narrow(LocalConfiguration.current.screenWidthDp)
    // Under 360 dp Search, Spending and Settings fold into one More menu; it closes by itself when the phone turns wide.
    var moreOpen by rememberSaveable { mutableStateOf(false) }
    val moreShown = moreOpen && narrow
    val shownUsage = usage?.takeIf { inChat && status is Connection.Connected }
    val words = ConnectionWords.of(status)
    val statusText = stringResource(words.res, *words.args.toTypedArray())
    val statusColor = when (words.tone) { ConnectionTone.Quiet -> Mts.InkMuted; ConnectionTone.Working -> Mts.BrandBlue; ConnectionTone.Warn -> Mts.Amber }
    val bus = remember { ReselectBus() }
    val wordsOf = rememberWords()
    CompositionLocalProvider(LocalGoTo provides go, LocalReselect provides bus.taps, LocalOpenSearch provides onOpenSearch, LocalAttention provides attention) {
        Box(Modifier.fillMaxSize().background(Mts.Surface000).sideSafe()) {
            Column(Modifier.fillMaxSize().statusBarsPadding()) {
                TopBar(
                    title = if (current == Place.Chat) stringResource(R.string.chat_head_title) else stringResource(current.label),
                    status = shownUsage?.text ?: subline(current)?.let { "$it \u00b7 $statusText" } ?: statusText,
                    statusColor = shownUsage?.let { ChatHead.text(it.tone) } ?: statusColor,
                    onSearch = onSearch, onSettings = onSettings, showSearch = current in SEARCH_PLACES, updateDot = updateDot,
                    onMore = if (narrow) ({ moreOpen = true }) else null, moreOpen = moreShown,
                    actions = { topActions(current) }, stopped = status is Connection.Stopped,
                    onStatus = shownUsage?.let { line -> { onUsage(line.target) } } ?: onStatus,
                    dotColor = shownUsage?.let { ChatHead.dot(it.tone) },
                    openWords = shownUsage?.let { ChatHead.usageWords(wordsOf, it) },
                    stackStatus = inChat,
                )
                strip(current)
                BannerSlot(attention)
                Box(Modifier.weight(1f).fillMaxWidth().imePadding()) { content(current); aboveBar(current) }
                // The bar slides under the keyboard as it rises and comes back as it falls, so the message box never hops by the bar's height at either end.
                val density = LocalDensity.current
                val barPx = with(density) { (SlimBarHeight + SlimBarLine).toPx() } + WindowInsets.navigationBars.getBottom(density)
                val ime = WindowInsets.ime
                val keyboardCoversBar by remember(barPx) { derivedStateOf { ImeBar.covers(barPx, ime.getBottom(density)) } }
                if (!keyboardCoversBar) {
                    Box(Modifier.layout { measurable, constraints ->
                        val placeable = measurable.measure(constraints)
                        val height = ImeBar.height(placeable.height, ime.getBottom(this))
                        layout(placeable.width, height) { placeable.place(0, 0) }
                    }.clipToBounds()) {
                        BottomBar(current, needs, notesDot, topicsDot, topicsUnread, awayDot) { onTab(it, it == current); if (it == current) { onGo(it); bus.tap(it) } else go(it) }
                    }
                }
            }
            if (moreShown) {
                MoreMenuLayer(
                    showSearch = current in SEARCH_PLACES, onSearch = onSearch, onSpending = onSpending?.takeIf { status is Connection.Connected }, spendingHint = spendingHint,
                    onSettings = onSettings, updateDot = updateDot, onClose = { moreOpen = false },
                )
            }
            overlay()
            // The Chat and the Inbox show these as cards already; everywhere else the tray brings them along.
            if (tray != null && (trayCovered || (!inChat && current != Place.Inbox))) AttentionPost(AttentionKind.Approval, "needs", content = tray)
            // Above the overlays, so an Undo from a page that covers the bar still shows; lifted over the bar while it is there.
            val navInset = with(LocalDensity.current) { WindowInsets.navigationBars.getBottom(this).toDp() }
            val lift = if (WindowInsets.isImeVisible) 0.dp else SlimBarHeight + SlimBarLine + navInset
            val decision = attention.visible(AttentionSlot.Decision)
            Column(Modifier.align(Alignment.BottomCenter).imePadding()) {
                SnackbarSlot(attention, aboveBar = if (decision == null) lift else 0.dp, belowBar = 0.dp)
                decision?.content?.let { Box(Modifier.padding(bottom = lift)) { it() } }
            }
        }
    }
}

@Composable
fun TopBar(
    title: String, status: String, statusColor: Color, onSearch: () -> Unit, onSettings: () -> Unit, showSearch: Boolean = true, updateDot: Boolean = false,
    actions: @Composable () -> Unit = {}, stopped: Boolean = false, onStatus: () -> Unit = {},
    /** The dot before the status when it is not the status colour (the usage line's green, amber or red). */
    dotColor: Color? = null,
    /** What TalkBack says for the title and status together, when the status is the usage line. */
    openWords: String? = null,
    /** Put the status under the title at any width, as the Chat head does. */
    stackStatus: Boolean = false,
    /** Under 360 dp: opens the More menu, which holds Search, Spending and Settings, and one button stands in for them. Null keeps the buttons. */
    onMore: (() -> Unit)? = null,
    /** True while the More menu is open, for TalkBack. */
    moreOpen: Boolean = false,
) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = TopBarHeight).background(Mts.Surface000).padding(start = 16.dp, end = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        val open = Modifier.weight(1f).heightIn(min = TouchTarget)
            .clickable(role = Role.Button, onClickLabel = if (openWords == null) stringResource(R.string.conn_open_label) else null, onClick = onStatus)
            .then(if (openWords == null) Modifier else Modifier.clearAndSetSemantics { contentDescription = openWords })
        TitleAndStatus(
            open, stacked = stackStatus,
            title = { Text(title, style = HqType.ScreenTitle, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.asHeading()) },
            status = {
                // The word says what HQ is doing, so it is read out when it changes; the dot alone would say nothing.
                Row(Modifier.semantics { liveRegion = LiveRegionMode.Polite }, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    if (stopped) Icon(HqIcons.Stop, null, Modifier.size(12.dp), tint = statusColor) else Box(Modifier.size(8.dp).background(dotColor ?: statusColor, CircleShape))
                    // The usage line is one line and may end in an ellipsis; a connection status is never cut, it wraps instead.
                    val oneLine = stackStatus || dotColor != null
                    Text(status, style = HqType.Caption, color = if (stopped || dotColor != null) statusColor else Mts.InkMuted, maxLines = if (oneLine) 1 else Int.MAX_VALUE, overflow = if (oneLine) TextOverflow.Ellipsis else TextOverflow.Clip)
                }
            },
        )
        if (onMore != null) {
            // Under 360 dp one button holds Search, Spending and Settings; the place's own buttons stay beside it.
            actions()
            val moreWords = stringResource(R.string.more_menu)
            IconButton(onMore, Modifier.size(TouchTarget).semantics { selected = moreOpen }.testTag("more-button")) {
                Box(contentAlignment = Alignment.TopEnd) {
                    Icon(HqIcons.MoreVertical, moreWords, Modifier.size(24.dp), tint = Mts.Ink)
                    if (updateDot) Box(Modifier.size(8.dp).background(Mts.BrandBlue, CircleShape).testTag("update-dot"))
                }
            }
        } else {
            // Search is on Notes and Chat only (owner decision: the other places have their own find or filter); the gear is everywhere.
            if (showSearch) IconButton(onSearch, Modifier.size(TouchTarget)) { Icon(HqIcons.Search, "Search", Modifier.size(24.dp), tint = Mts.Ink) }
            actions()
            val gearWords = stringResource(if (updateDot) R.string.upd_gear_dot else R.string.settings_title)
            IconButton(onSettings, Modifier.size(TouchTarget)) {
                Box(contentAlignment = Alignment.TopEnd) {
                    Icon(HqIcons.Gear, gearWords, Modifier.size(24.dp), tint = Mts.Ink)
                    if (updateDot) Box(Modifier.size(8.dp).background(Mts.BrandBlue, CircleShape).testTag("update-dot"))
                }
            }
        }
    }
}

/** Search is on the places that hold things to look through: Notes, Chat and the Inbox. The gear is on every place. */
private val SEARCH_PLACES = setOf(Place.Notes, Place.Chat, Place.Inbox)

/**
 * The slim bar: Vault, Chat, Topics and Inbox, one 56 dp row under a line, each an icon over its name. The selected place has a
 * green bar on top of it. [needs] is the only number: what is stopped until the person acts.
 */
@Composable
fun BottomBar(current: Place, needs: Int, notesDot: Boolean = false, topicsDot: Boolean = false, topicsUnread: Int = 0, awayDot: Boolean = false, onSelect: (Place) -> Unit) {
    val navInset = with(LocalDensity.current) { WindowInsets.navigationBars.getBottom(this).toDp() }
    val w = rememberWords()
    Column(Modifier.fillMaxWidth().background(Mts.Surface100).testTag("slim-bar")) {
        Box(Modifier.fillMaxWidth().height(SlimBarLine).background(Mts.Hairline))
        Row(Modifier.fillMaxWidth().heightIn(min = SlimBarHeight)) {
            for (place in Place.bar) {
                val selected = place == current
                Box(
                    Modifier.weight(1f).heightIn(min = SlimBarHeight)
                        .selectable(selected, role = Role.Tab, onClick = { onSelect(place) })
                        .semantics {
                            if (place == Place.Inbox && needs == 1) contentDescription = w.s(R.string.nav_inbox_needs_one)
                            else if (place == Place.Inbox && needs > 1) contentDescription = w.s(R.string.nav_inbox_needs_many, needs)
                            else if (place == Place.Inbox && awayDot) contentDescription = w.s(R.string.nav_inbox_away)
                            else if (place == Place.Topics && topicsUnread > 0) contentDescription = w.n(R.plurals.topic_list_tab_unread, topicsUnread, topicsUnread.toString())
                            else if (place == Place.Topics && topicsDot) contentDescription = w.s(R.string.topic_list_tab_working)
                        },
                    contentAlignment = Alignment.Center,
                ) {
                    // The green bar over the selected place, hanging from the line.
                    if (selected) Box(Modifier.align(Alignment.TopCenter).fillMaxWidth().padding(horizontal = 24.dp).height(3.dp).background(Mts.BrandGreen, RoundedCornerShape(bottomStart = 3.dp, bottomEnd = 3.dp)))
                    Column(Modifier.padding(vertical = 4.dp), verticalArrangement = Arrangement.spacedBy(2.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                        Box(Modifier.height(ChatMark), contentAlignment = Alignment.Center) {
                            when (place) {
                                Place.Chat -> ChatMark(selected)
                                Place.Inbox -> PlaceIcon(place, selected, dot = needs == 0 && awayDot, dotTag = "away-dot", count = needs, countTag = "inbox-count", countColor = Mts.Amber)
                                Place.Topics -> PlaceIcon(place, selected, dot = topicsDot, dotTag = "topics-dot", count = topicsUnread, countTag = "topics-count")
                                else -> PlaceIcon(place, selected, dot = place == Place.Notes && notesDot, dotTag = "notes-dot", dotWords = stringResource(R.string.notes_dot_new))
                            }
                        }
                        Text(stringResource(place.label), style = HqType.NavLabel, color = if (selected) Mts.Ink else Mts.InkMuted, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                }
            }
        }
        Box(Modifier.fillMaxWidth().height(navInset))
    }
}

@Composable
private fun PlaceIcon(place: Place, selected: Boolean, dot: Boolean, dotTag: String, dotWords: String? = null, count: Int = 0, countTag: String = "", countColor: Color = Mts.BrandGreen) {
    Box {
        Icon(place.icon!!, null, Modifier.size(24.dp), tint = if (selected) Mts.BrandGreen else Mts.InkMuted)
        if (count > 0) TabCount(count, countTag, countColor)
        else if (dot) Box(Modifier.align(Alignment.TopEnd).offset(x = 4.dp, y = (-2).dp).size(8.dp).background(Mts.BrandGreen, CircleShape).testTag(dotTag).then(if (dotWords == null) Modifier else Modifier.semantics { contentDescription = dotWords }))
    }
}

/** The HQ mark from the design at 28 dp, with a green ring in Chat. */
@Composable
private fun ChatMark(selected: Boolean) {
    Box(Modifier.size(ChatMark).clip(CircleShape).background(Mts.LauncherGround).border(2.dp, if (selected) Mts.BrandGreen else Mts.Hairline, CircleShape)) {
        Image(painterResource(R.drawable.hq_mark), null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop)
    }
}

/** The number on the corner of a tab's mark. */
@Composable
private fun BoxScope.TabCount(count: Int, tag: String, color: Color) {
    Text(
        Counts.navBadge(count), style = HqType.Badge, color = Mts.OnGreen, textAlign = TextAlign.Center,
        modifier = Modifier.align(Alignment.TopEnd).offset(x = 10.dp, y = (-8).dp).testTag(tag)
            .widthIn(min = 16.dp).heightIn(min = 16.dp).background(color, RoundedCornerShape(8.dp)).padding(horizontal = 4.dp),
    )
}

private val TitleMinWidth = 72.dp
private val TitleStatusGap = 12.dp

/**
 * The title and its status word. The status has priority: it takes the width it needs and the title gets the rest, cut
 * with an ellipsis. When the title could not keep [TitleMinWidth] beside it, the status goes under the title instead (and
 * wraps if it must), at any text size, so the word that matters (Offline, Starting, Stopped) is never the one cut.
 */
@Composable
private fun TitleAndStatus(modifier: Modifier, title: @Composable () -> Unit, status: @Composable () -> Unit, stacked: Boolean = false) {
    androidx.compose.ui.layout.Layout({ Box { title() }; Box { status() } }, modifier) { measurables, constraints ->
        val (titleM, statusM) = measurables
        val gap = TitleStatusGap.roundToPx()
        val max = constraints.maxWidth
        val statusNatural = statusM.maxIntrinsicWidth(Int.MAX_VALUE)
        val titleMin = minOf(titleM.maxIntrinsicWidth(Int.MAX_VALUE), TitleMinWidth.roundToPx())
        if (!stacked && statusNatural + gap + titleMin <= max) {
            val s = statusM.measure(androidx.compose.ui.unit.Constraints(maxWidth = statusNatural))
            val t = titleM.measure(androidx.compose.ui.unit.Constraints(maxWidth = max - gap - s.width))
            val h = maxOf(t.height, s.height, constraints.minHeight)
            layout(max, h) { t.placeRelative(0, (h - t.height) / 2); s.placeRelative(t.width + gap, (h - s.height) / 2) }
        } else {
            val t = titleM.measure(androidx.compose.ui.unit.Constraints(maxWidth = max))
            val s = statusM.measure(androidx.compose.ui.unit.Constraints(maxWidth = max))
            val h = maxOf(t.height + s.height, constraints.minHeight)
            val top = (h - t.height - s.height) / 2
            layout(max, h) { t.placeRelative(0, top); s.placeRelative(0, top + t.height) }
        }
    }
}
