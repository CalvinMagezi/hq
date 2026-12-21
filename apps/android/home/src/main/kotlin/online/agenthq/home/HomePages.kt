package online.agenthq.home

import androidx.compose.animation.core.snap
import androidx.compose.foundation.gestures.ScrollScope
import androidx.compose.foundation.gestures.TargetedFlingBehavior
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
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

private const val MIN_TODAY_ROWS = 3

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
    state: HqState?,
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
    val hqApp = snapshot?.apps?.firstOrNull { it.packageName == HQ_PACKAGE }
    val canEdit = if (minimal) pager.currentPage == TODAY_PAGE
        else pager.currentPage != TODAY_PAGE && visibility.showIconGrid
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val dockFits = maxWidth >= Tokens.TouchTarget &&
            maxHeight >= Tokens.TouchTarget * 2 + Tokens.TileHeight * MIN_TODAY_ROWS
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
                        state, locked, hq, hqApp, actions::launch, reduceMotion, minimal, openSearch, arrangement, actions.todayWidgets,
                    )
                    minimal -> AlphabeticalApps(snapshot?.apps.orEmpty(), reduceMotion, actions::launch)
                    page >= pages -> AddHomePage(
                        actions::addPage, Modifier.homeTarget(arrangement, HomeTarget(emptyPage = page)),
                    )
                    else -> ExistingHomePage(page, snapshot, state, locked, arrangement, tilt, actions::launch, openSearch, widgets, hq)
                }
            }
            if (!minimal) {
                PageDots(pager.currentPage, pager.pageCount)
                HomeRow(snapshot, List(DOCK_SLOTS) { HomeCell.Dock(it) }, arrangement, tilt, actions::launch)
            } else if (dockFits && !arrangement.editing) {
                val favourites = actions.favourites.resolve(snapshot?.byId.orEmpty())
                    .filter { it.packageName != HQ_PACKAGE }
                if (hqApp != null || favourites.isNotEmpty()) MinimalDock(hqApp, favourites, actions::launch)
            }
        }
    }
}

@Composable
private fun HomeToday(
    state: HqState?,
    locked: Boolean,
    hq: HomeHqControls,
    hqApp: LaunchableApp?,
    launch: (LaunchableApp) -> Unit,
    reduceMotion: Boolean,
    minimal: Boolean,
    openSearch: () -> Unit,
    arrangement: HomeArrangement,
    todayWidgets: TodayWidgetVisibility,
) {
    val context = LocalContext.current
    val target = if (minimal) Modifier.homeTarget(arrangement, HomeTarget(emptyPage = TODAY_PAGE.toHomePage()))
        else Modifier
    val now = System.currentTimeMillis()
    val widgetRows = if (minimal) todayWidgetRows(state, locked, now, todayWidgets) else null
    var pendingApprovalId by remember { mutableStateOf<String?>(null) }
    var seenUpdatedAt by remember { mutableStateOf(state?.updatedAt ?: 0L) }
    var sendFailed by remember { mutableStateOf(false) }
    val stamp = state?.updatedAt ?: 0L
    LaunchedEffect(stamp) {
        if (stamp != seenUpdatedAt) {
            seenUpdatedAt = stamp
            pendingApprovalId = null
            sendFailed = false
        }
    }
    val failApproval = { id: String, verdict: ApprovalVerdict ->
        pendingApprovalId = id
        if (!context.sendApprovalVerdict(id, verdict)) {
            pendingApprovalId = null
            sendFailed = true
        }
    }
    val sendAsk = { id: String, optionId: String ->
        pendingApprovalId = id
        if (!context.sendAskChoice(id, optionId)) {
            pendingApprovalId = null
            sendFailed = true
        }
    }
    val widgetSlot: (@Composable () -> Unit)? = if (widgetRows != null && widgetRows.hasContent) {
        {
            TodayWidgetGroup(
                widgetRows.copy(approvalFailed = widgetRows.approvalFailed || sendFailed),
                pendingApprovalId,
                now,
                failApproval,
                sendAsk,
                onOpenAsks = { context.openHqLink("hq://inbox") },
                onOpenNote = { path -> context.openHqLink(noteHqLink(path)) },
                onOpenVault = { context.openHqLink("hq://vault") },
                onOpenHelper = { id -> context.openHqLink(helperHqLink(id)) },
                onOpenCalendar = { context.openCalendarApp() },
            )
        }
    } else null
    Column(target.fillMaxSize()) {
        if (minimal) HomeSearchPill(openSearch)
        val status: (@Composable () -> Unit)? = if (minimal && state != null) {
            { HqStrip(state, locked, hqApp?.let { { launch(it) } }) }
        } else null
        TodayPage(
            todayRows(state, hq.digest, locked, now), hq.mode, reduceMotion, hq.setMode,
            modifier = if (minimal) Modifier.fillMaxWidth() else Modifier.fillMaxSize(),
            status = status,
            replacePanels = minimal,
            widgets = widgetSlot,
        ) { context.openHq(it) }
    }
}

@Composable
private fun ExistingHomePage(
    page: Int,
    snapshot: LauncherSnapshot?,
    state: HqState?,
    locked: Boolean,
    arrangement: HomeArrangement,
    tilt: () -> Float,
    launch: (LaunchableApp) -> Unit,
    openSearch: () -> Unit,
    widgets: HomeWidgetHost,
    hq: HomeHqControls,
) {
    Column(Modifier.fillMaxSize()) {
        if (page == 0 && state != null) {
            val hqApp = snapshot?.apps?.firstOrNull { it.packageName == HQ_PACKAGE }
            HqStrip(state, locked, hqApp?.let { { launch(it) } })
        }
        if (page == 0) HomeSearchPill(openSearch)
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
