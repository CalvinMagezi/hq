package online.agenthq.home

import androidx.compose.animation.core.snap
import androidx.compose.foundation.gestures.ScrollScope
import androidx.compose.foundation.gestures.TargetedFlingBehavior
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.PagerDefaults
import androidx.compose.foundation.pager.PagerState
import androidx.compose.foundation.rememberOverscrollEffect
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay

private const val MIN_TODAY_ROWS = 3
/** Below this height the row of suggested apps would leave Today no room of its own, as on a phone held sideways. */
private val SuggestedMinHeight = 520.dp
private const val ANSWER_WAIT_MS = 30_000L

internal data class HomeHqControls(
    val mode: Mode,
    val setMode: (Mode) -> Unit,
    val digest: DigestState,
    val acting: Boolean,
    val onStop: () -> Unit,
)

@Composable
internal fun HomePages(
    snapshot: LauncherSnapshot?,
    early: LauncherSnapshot?,
    feed: HqFeed,
    locked: Boolean,
    pager: PagerState,
    arrangement: HomeArrangement,
    actions: HomeActions,
    openDrawer: () -> Unit,
    openSearch: () -> Unit,
    widgets: HomeWidgetHost,
    hq: HomeHqControls,
    wallpaper: HomeWallpaper,
) {
    val drawerLabel = stringResource(R.string.open_all_apps)
    val editLabel = stringResource(R.string.edit_home)
    val style = actions.homeStyle
    val minimal = style == HomeStyle.Minimal
    val visibility = hq.mode.visibility()
    val reduceMotion = snapshot?.layout?.reduceMotion == true
    val tilt = homeWiggle(!minimal && arrangement.editing && visibility.showIconGrid && !reduceMotion)
    val pages = visibility.visibleHomePages(snapshot?.layout?.pageCount ?: 1, style)
    // Until the whole list is read, the dock and the HQ button are drawn from the few apps read first.
    val docked = snapshot ?: early
    val hqApp = docked?.apps?.firstOrNull { it.packageName == HQ_PACKAGE }
    val canEdit = if (minimal) pager.currentPage == TODAY_PAGE
        else pager.currentPage != TODAY_PAGE && visibility.showIconGrid
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val dockFits = maxWidth >= Tokens.TouchTarget &&
            maxHeight >= Tokens.TouchTarget * 2 + Tokens.TileHeight * MIN_TODAY_ROWS
        val suggestedFits = dockFits &&
            maxHeight >= Tokens.TouchTarget * 2 + Tokens.TileHeight * (MIN_TODAY_ROWS + 1)
        // In a meeting or focusing, home does not offer distractions.
        val suggested = if (minimal && suggestedFits && maxHeight >= SuggestedMinHeight && !locked && !arrangement.editing && hq.mode == Mode.Normal &&
            actions.todayWidgets.shows(TodayWidget.Suggested)
        ) {
            val inDock = actions.favourites.ids.toHashSet()
            snapshot?.apps.orEmpty().forEach { if (it.packageName == HQ_PACKAGE) inDock += it.id }
            suggestedApps(actions.rankedApps, snapshot?.byId.orEmpty(), inDock)
        } else emptyList()
        Column(Modifier.fillMaxSize(), horizontalAlignment = Alignment.CenterHorizontally) {
            if (arrangement.editing && canEdit) {
                if (minimal) HomeEditButtons(actions, null, wallpaper)
                else EditControls(pager, arrangement, actions, widgets, wallpaper)
            }
            HorizontalPager(
                state = pager,
                reverseLayout = LocalLayoutDirection.current == LayoutDirection.Rtl,
                overscrollEffect = if (reduceMotion) null else rememberOverscrollEffect(),
                flingBehavior = homePagerFling(pager, reduceMotion),
                userScrollEnabled = !arrangement.holdingIcon,
                // Keeps the app list built beside Today, so the first swipe to it does not stutter.
                beyondViewportPageCount = if (minimal) 1 else 0,
                modifier = Modifier.weight(1f).fillMaxWidth().testTag("home-pager").semantics {
                    customActions = buildList {
                        add(CustomAccessibilityAction(drawerLabel) { openDrawer(); true })
                        if (canEdit) add(CustomAccessibilityAction(editLabel) { arrangement.editing = true; true })
                    }
                },
            ) { index ->
                val page = index.toHomePage()
                when {
                    index == TODAY_PAGE -> HomeToday(
                        feed, locked, hq, hqApp, actions::launch, reduceMotion, minimal, openSearch, arrangement, actions.todayWidgets,
                        suggested, suggestedFits,
                    )
                    minimal -> AlphabeticalApps(docked?.apps.orEmpty(), reduceMotion, actions::launch, openSearch, loading = snapshot == null)
                    page >= pages -> AddHomePage(
                        actions::addPage, Modifier.homeTarget(arrangement, HomeTarget(emptyPage = page)),
                    )
                    else -> ExistingHomePage(page, snapshot, feed, locked, arrangement, tilt, actions::launch, openSearch, widgets, hq)
                }
            }
            if (!minimal) {
                PageDots(pager.currentPage, pager.pageCount)
                HomeRow(snapshot, List(DOCK_SLOTS) { HomeCell.Dock(it) }, arrangement, tilt, actions::launch)
            } else if (dockFits && !arrangement.editing) {
                val favourites = actions.favourites.resolve(docked?.byId.orEmpty())
                    .filter { it.packageName != HQ_PACKAGE }
                if (hqApp != null || favourites.isNotEmpty()) {
                    Box(Modifier.readableWidth()) { MinimalDock(hqApp, favourites, reduceMotion, actions::launch, actions::moveFavourite) }
                } else if (docked == null) {
                    // The apps are on their way: keep their place, so nothing jumps when they land.
                    Spacer(Modifier.height(Tokens.TouchTarget))
                }
            }
        }
    }
}

@Composable
private fun HomeToday(
    feed: HqFeed,
    locked: Boolean,
    hq: HomeHqControls,
    hqApp: LaunchableApp?,
    launch: (LaunchableApp) -> Unit,
    reduceMotion: Boolean,
    minimal: Boolean,
    openSearch: () -> Unit,
    arrangement: HomeArrangement,
    todayWidgets: TodayWidgetVisibility,
    suggested: List<LaunchableApp>,
    roomy: Boolean,
) {
    val context = LocalContext.current
    val state = feed.state
    val now = rememberNow()
    // Coming back after a while, the feed still calls its facts live until HQ is read again. They are drawn as held, never dropped.
    val held = feed.phase == HqPhase.Reconnecting || state?.isStale(now) == true
    val target = if (minimal) Modifier.homeTarget(arrangement, HomeTarget(emptyPage = TODAY_PAGE.toHomePage()))
        else Modifier
    val widgetRows = if (minimal) todayWidgetRows(state, locked, now, todayWidgets, held) else null
    var sent by remember { mutableStateOf<SentAnswer?>(null) }
    var seenUpdatedAt by remember { mutableStateOf(state?.updatedAt ?: 0L) }
    var sendFailed by remember { mutableStateOf(false) }
    var noAnswer by remember { mutableStateOf(false) }
    val stamp = state?.updatedAt ?: 0L
    LaunchedEffect(stamp) {
        if (stamp != seenUpdatedAt) {
            seenUpdatedAt = stamp
            sendFailed = false
            noAnswer = false
        }
    }
    // A busy HQ says something every few seconds; only what it says about this answer brings the buttons back.
    LaunchedEffect(state) {
        if (sent?.answered(state) == true) sent = null
    }
    LaunchedEffect(sent) {
        if (sent == null) return@LaunchedEffect
        noAnswer = false
        delay(ANSWER_WAIT_MS)
        // HQ still lists it as waiting, so the buttons come back.
        sent = null
        noAnswer = true
    }
    val failApproval = { id: String, verdict: ApprovalVerdict ->
        // A new tap is a new try: what the last one said no longer stands.
        sendFailed = false
        noAnswer = false
        sent = SentAnswer.to(id, state)
        if (!context.sendApprovalVerdict(id, verdict)) {
            sent = null
            sendFailed = true
        }
    }
    val sendAsk = { id: String, optionId: String ->
        sendFailed = false
        noAnswer = false
        sent = SentAnswer.to(id, state)
        if (!context.sendAskChoice(id, optionId)) {
            sent = null
            sendFailed = true
        }
    }
    fun widgetSlot(rows: TodayWidgetRows?): (@Composable () -> Unit)? = if (rows != null && rows.hasContent) {
        {
            TodayWidgetGroup(
                rows,
                sent?.id,
                noAnswer,
                now,
                failApproval,
                sendAsk,
                onOpenAsks = { context.openHqLink("hq://inbox") },
                onOpenNote = { path -> context.openHqLink(noteHqLink(path)) },
                onOpenVault = { context.openHqLink("hq://vault") },
                onOpenHelper = { id -> context.openHqLink(helperHqLink(id)) },
                onOpenCalendar = { context.openCalendarApp() },
                onOpenTasks = { context.openHq(HqDestination.TASKS) },
            )
        }
    } else null
    val shown = widgetRows?.copy(approvalFailed = widgetRows.approvalFailed || sendFailed)
    Column(Modifier.fillMaxSize()) {
        BoxWithConstraints(target.weight(1f).fillMaxWidth()) {
            // A wide screen puts what waits on the owner on the left and everything else beside it.
            val beside = shown?.withoutNeeds()?.takeIf { it.hasContent && maxWidth >= Tokens.TwoColumnsFrom }
            Column(if (beside != null) Modifier.fillMaxSize() else Modifier.readableWidth().fillMaxHeight()) {
                // A short screen keeps its room for what needs the owner.
                if (minimal && roomy) {
                    val events = state?.calendarEvents.takeUnless { locked }.orEmpty()
                    HomeHeader(nextUp(events, now), now)
                }
                val status: (@Composable () -> Unit)? = if (minimal) hqStatus(feed, locked, hqApp, launch) else null
                val classicStatus: (@Composable () -> Unit)? =
                    if (!minimal && feed.phase == HqPhase.Connecting) hqStatus(feed, locked, hqApp, launch) else null
                Row(Modifier.weight(1f).fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Tokens.Inset)) {
                    TodayPage(
                        todayRows(state, hq.digest, locked, now, held), hq.mode, reduceMotion, hq.setMode,
                        modifier = Modifier.weight(1f).then(if (minimal) Modifier else Modifier.fillMaxHeight()),
                        status = status ?: classicStatus,
                        replacePanels = minimal,
                        widgets = widgetSlot(if (beside != null) shown.onlyNeeds() else shown),
                        connecting = feed.phase == HqPhase.Connecting,
                    ) { context.openHq(it) }
                    if (beside != null) {
                        LazyColumn(Modifier.weight(1f).testTag("home-beside")) { item { widgetSlot(beside)?.invoke() } }
                    }
                }
            }
        }
        if (suggested.isNotEmpty()) Box(Modifier.readableWidth()) { SuggestedRow(suggested, launch) }
        // Under the thumb, with the apps.
        if (minimal) Box(Modifier.readableWidth()) { HomeSearchPill(openSearch, hqApp, launch) }
    }
}

/** What waits on an answer from the owner. */
internal fun TodayWidgetRows.onlyNeeds(): TodayWidgetRows =
    TodayWidgetRows(approvalCount = approvalCount, approvals = approvals, approvalFailed = approvalFailed, asks = asks)

/** Everything else there is to look at. */
internal fun TodayWidgetRows.withoutNeeds(): TodayWidgetRows =
    copy(approvalCount = 0, approvals = emptyList(), approvalFailed = false, asks = emptyList())

/** The card that says how HQ is doing: live facts, facts from before it went away, or that it is on its way. */
private fun hqStatus(
    feed: HqFeed,
    locked: Boolean,
    hqApp: LaunchableApp?,
    launch: (LaunchableApp) -> Unit,
): (@Composable () -> Unit)? {
    val open: (() -> Unit)? = hqApp?.let { { launch(it) } }
    val state = feed.state
    if (state != null) {
        return {
            val note = if (feed.phase == HqPhase.Reconnecting && !feed.quiet) reconnectingNote(feed.ageMinutes) else null
            HqStrip(state, locked, open, note)
        }
    }
    if (feed.phase != HqPhase.Connecting) return null
    return { HqConnecting(open) }
}

@Composable
private fun ExistingHomePage(
    page: Int,
    snapshot: LauncherSnapshot?,
    feed: HqFeed,
    locked: Boolean,
    arrangement: HomeArrangement,
    tilt: () -> Float,
    launch: (LaunchableApp) -> Unit,
    openSearch: () -> Unit,
    widgets: HomeWidgetHost,
    hq: HomeHqControls,
) {
    Column(Modifier.fillMaxSize()) {
        if (page == 0) {
            val hqApp = snapshot?.apps?.firstOrNull { it.packageName == HQ_PACKAGE }
            hqStatus(feed, locked, hqApp, launch)?.invoke()
        }
        if (page == 0) HomeSearchPill(openSearch, snapshot?.apps?.firstOrNull { it.packageName == HQ_PACKAGE }, launch)
        if (hq.mode == Mode.Focus) FocusNotice { hq.setMode(Mode.Normal) }
        HomeGrid(page, snapshot, Modifier.weight(1f), arrangement, tilt, launch, widgets, hq.mode.visibility().showIconGrid)
    }
}

@Composable
private fun EditControls(
    pager: PagerState,
    arrangement: HomeArrangement,
    actions: HomeActions,
    widgets: HomeWidgetHost,
    wallpaper: HomeWallpaper,
) {
    var pickerPage by remember { mutableStateOf<Int?>(null) }
    val add: (() -> Unit)? = if (widgets.adding) null else ({ pickerPage = pager.currentPage.toHomePage() })
    HomeEditButtons(actions, add, wallpaper)
    val page = pickerPage ?: return
    HomeWidgetPicker(widgets, close = { pickerPage = null }) { provider ->
        pickerPage = null
        val grid = arrangement.size(HomeTarget(emptyPage = page)) ?: return@HomeWidgetPicker
        val span = WidgetSpan.fromSize(
            provider.minWidth, provider.minHeight, grid.width.toFloat() / HOME_COLUMNS, grid.height.toFloat() / HOME_ROWS,
        )
        widgets.add(provider, page, span)
    }
}

@Composable
private fun homePagerFling(pager: PagerState, reduceMotion: Boolean): TargetedFlingBehavior {
    if (!reduceMotion) return PagerDefaults.flingBehavior(pager)
    val snapFling = PagerDefaults.flingBehavior(pager, snapAnimationSpec = snap())
    return remember(snapFling) {
        object : TargetedFlingBehavior {
            override suspend fun ScrollScope.performFling(
                initialVelocity: Float,
                onRemainingDistanceUpdated: (Float) -> Unit,
            ): Float = with(snapFling) { performFling(0f, onRemainingDistanceUpdated) }
        }
    }
}

/** One Approve, Decline or quick choice on its way to HQ, with what HQ said about it when it was tapped. */
internal data class SentAnswer(val id: String, private val questionId: String?, private val errorAt: Long) {
    /** HQ no longer lists what was answered as waiting, or says the answer failed. */
    fun answered(state: HqState?): Boolean {
        if (state == null) return false
        if (state.approvalErrorAt != 0L && state.approvalErrorAt != errorAt) return true
        return state.approvalItems.none { it.id == id } && state.askItems.none { it.id == id && it.questionId == questionId }
    }

    companion object {
        fun to(id: String, state: HqState?) =
            SentAnswer(id, state?.askItems?.firstOrNull { it.id == id }?.questionId, state?.approvalErrorAt ?: 0L)
    }
}
