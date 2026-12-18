package online.agenthq.home

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.PagerState
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics

@Composable
internal fun HomeScreen(
    repository: LauncherRepository,
    widgets: HomeWidgetHost,
    state: HqState?,
    locked: Boolean,
    drawerOpening: DrawerOpening?,
    setDrawerOpening: (DrawerOpening?) -> Unit,
) {
    val snapshot = repository.snapshot
    val arrangement = remember { HomeArrangement() }
    val pages = snapshot?.layout?.pageCount ?: 1
    val pager = rememberPagerState { pages + if (arrangement.editing) 1 else 0 }
    val actions = rememberHomeActions(repository, arrangement, pager)
    val drawerOpen = drawerOpening != null
    val closeDrawer = { setDrawerOpening(null) }
    val openDrawer = { setDrawerOpening(DrawerOpening.BROWSE) }
    val openSearch = { setDrawerOpening(DrawerOpening.SEARCH) }
    BackHandler(drawerOpen || arrangement.editing) {
        if (drawerOpen) closeDrawer() else actions.finishEditing()
    }

    Box(
        Modifier.fillMaxSize().background(Tokens.Ground).homeGestures(
            arrangement,
            begin = { at -> beginHomePress(at, arrangement, snapshot, pager.currentPage, drawerOpen) },
            closeDrawer = closeDrawer,
            drop = actions::drop,
            dropWidget = actions::dropWidget,
        ),
    ) {
        val swipe = if (drawerOpen || arrangement.holdingIcon) Modifier else Modifier.openOnSwipe(openDrawer)
        Column(Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.safeDrawing)
            .padding(horizontal = Tokens.Inset).then(swipe)) {
            if (drawerOpening != null) {
                AppDrawer(snapshot?.apps.orEmpty(), arrangement, state, locked, drawerOpening, closeDrawer, actions::launch)
            } else {
                HomePages(snapshot, state, locked, pager, arrangement, actions, openDrawer, openSearch, widgets)
            }
        }
        DraggedHomeIcon(arrangement)
        DraggedHomeWidget(arrangement)
        arrangement.menu?.let { HomeAppMenu(it, arrangement, actions, snapshot?.layout?.reduceMotion == true) }
    }
    FlipPageAtEdge(arrangement, pager, pages)
    val addedPage = widgets.addedPage
    LaunchedEffect(addedPage) {
        if (addedPage != null) {
            pager.scrollToPage(addedPage)
            widgets.consumeAddedPage()
        }
    }
}

@Composable
private fun HomePages(
    snapshot: LauncherSnapshot?,
    state: HqState?,
    locked: Boolean,
    pager: PagerState,
    arrangement: HomeArrangement,
    actions: HomeActions,
    openDrawer: () -> Unit,
    openSearch: () -> Unit,
    widgets: HomeWidgetHost,
) {
    val drawerLabel = stringResource(R.string.open_all_apps)
    val editLabel = stringResource(R.string.edit_home)
    val tilt = homeWiggle(arrangement.editing && snapshot?.layout?.reduceMotion != true)
    val pages = snapshot?.layout?.pageCount ?: 1
    Column(Modifier.fillMaxSize()) {
        if (arrangement.editing) WidgetEditControls(pager, arrangement, actions, widgets)
        HorizontalPager(
            state = pager,
            userScrollEnabled = !arrangement.holdingIcon,
            modifier = Modifier.weight(1f).fillMaxWidth().semantics {
                customActions = listOf(
                    CustomAccessibilityAction(drawerLabel) { openDrawer(); true },
                    CustomAccessibilityAction(editLabel) { arrangement.editing = true; true },
                )
            },
        ) { page ->
            if (page >= pages) AddHomePage(actions::addPage, Modifier.homeTarget(arrangement, HomeTarget(emptyPage = page)))
            else ExistingHomePage(page, snapshot, state, locked, arrangement, tilt, actions::launch, openSearch, widgets)
        }
        PageDots(pager.currentPage, pager.pageCount)
        HomeRow(snapshot, List(DOCK_SLOTS) { HomeCell.Dock(it) }, arrangement, tilt, actions::launch)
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
) {
    Column(Modifier.fillMaxSize()) {
        if (page == 0 && state != null) {
            val hq = snapshot?.apps?.firstOrNull { it.packageName == HQ_PACKAGE }
            HqStrip(state, locked, hq?.let { { launch(it) } })
        }
        if (page == 0) HomeSearchPill(openSearch)
        HomeGrid(page, snapshot, Modifier.weight(1f), arrangement, tilt, launch, widgets)
    }
}

private fun beginHomePress(
    at: Offset,
    arrangement: HomeArrangement,
    snapshot: LauncherSnapshot?,
    page: Int,
    drawer: Boolean,
) {
    val background = HomeTarget(emptyPage = page)
    val target = arrangement.hit(at, page, drawer)
        ?: background.takeIf { !drawer && arrangement.bounds(it)?.contains(at) == true }
    val widget = snapshot?.layout?.widgetAt(target?.cell)
    if (widget != null) {
        if (arrangement.editing) arrangement.beginWidget(at, widget)
        return
    }
    val id = target?.drawerId ?: target?.cell?.let { snapshot?.layout?.get(it) }
    arrangement.begin(at, target, id?.let { snapshot?.byId?.get(it) })
}

@Composable
private fun WidgetEditControls(
    pager: PagerState,
    arrangement: HomeArrangement,
    actions: HomeActions,
    widgets: HomeWidgetHost,
) {
    var pickerPage by remember { mutableStateOf<Int?>(null) }
    val add: (() -> Unit)? = if (widgets.adding) null else ({ pickerPage = pager.currentPage })
    HomeEditButtons(actions::finishEditing, add)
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
private fun Modifier.openOnSwipe(openDrawer: () -> Unit): Modifier {
    val open = rememberUpdatedState(openDrawer)
    return pointerInput(Unit) {
        val threshold = Tokens.SwipeDistance.toPx()
        var distance = 0f
        detectVerticalDragGestures(
            onDragStart = { distance = 0f },
            onVerticalDrag = { _, delta -> distance += delta },
            onDragEnd = { if (distance <= -threshold) open.value() },
        )
    }
}

@Composable
private fun rememberHomeActions(
    repository: LauncherRepository,
    arrangement: HomeArrangement,
    pager: PagerState,
): HomeActions {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    return remember(repository, arrangement, pager, context, scope) {
        HomeActions(repository, arrangement, pager, scope) { context.showMessage(it) }
    }
}
