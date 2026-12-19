package online.agenthq.home

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.pager.PagerState
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.Saver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTagsAsResourceId

@Composable
internal fun HomeScreen(
    repository: LauncherRepository,
    widgets: HomeWidgetHost,
    state: HqState?,
    locked: Boolean,
    drawerOpening: DrawerOpening?,
    setDrawerOpening: (DrawerOpening?) -> Unit,
    hq: HomeHqControls,
    wallpaper: HomeWallpaper,
) {
    val snapshot = repository.snapshot
    val arrangement = rememberSaveable(saver = HomeArrangementSaver) { HomeArrangement() }
    val layoutPages = snapshot?.layout?.pageCount ?: 1
    val visibility = hq.mode.visibility()
    val pager = rememberPagerState(initialPage = FIRST_HOME_PAGE) {
        visibility.pagerPages(layoutPages, arrangement.editing)
    }
    val actions = rememberHomeActions(repository, arrangement, pager)
    val drawerOpen = drawerOpening != null
    val closeDrawer = { setDrawerOpening(null) }
    val openDrawer = { setDrawerOpening(DrawerOpening.BROWSE) }
    val openSearch = { setDrawerOpening(DrawerOpening.SEARCH) }
    BackHandler(drawerOpen || arrangement.editing) {
        if (drawerOpen) closeDrawer() else actions.finishEditing()
    }

    Box(
        Modifier.fillMaxSize().then(if (drawerOpen) Modifier.background(Tokens.Ground) else Modifier).semantics { testTagsAsResourceId = true }.homeGestures(
            arrangement,
            begin = { at -> beginHomePress(at, arrangement, snapshot, pager.currentPage.toHomePage(), drawerOpen) },
            closeDrawer = closeDrawer,
            drop = actions::drop,
            dropWidget = actions::dropWidget,
        ),
    ) {
        val swipe = if (drawerOpen || arrangement.holdingIcon || pager.currentPage == TODAY_PAGE) Modifier else Modifier.openOnSwipe(openDrawer)
        Column(Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.safeDrawing)
            .padding(horizontal = Tokens.Inset).then(swipe)) {
            ActingChipSlot(hq.acting, hq.onStop)
            if (drawerOpening != null) {
                AppDrawer(snapshot?.apps.orEmpty(), arrangement, state, locked, drawerOpening, closeDrawer, actions::launch)
            } else {
                HomePages(snapshot, state, locked, pager, arrangement, actions, openDrawer, openSearch, widgets, hq, wallpaper)
            }
        }
        DraggedHomeIcon(arrangement)
        DraggedHomeWidget(arrangement)
        arrangement.menu?.let { HomeAppMenu(it, arrangement, actions, snapshot?.layout?.reduceMotion == true) }
    }
    FlipPageAtEdge(arrangement, pager, visibility.visibleHomePages(layoutPages))
    val addedPage = widgets.addedPage
    LaunchedEffect(addedPage, visibility, layoutPages) {
        if (addedPage != null) {
            val last = visibility.visibleHomePages(layoutPages).toPagerPage() - 1
            pager.scrollToPage(addedPage.toPagerPage().coerceAtMost(last))
            widgets.consumeAddedPage()
        }
    }
}

// Wallpaper colors can recreate the activity during an editing session.
private val HomeArrangementSaver = Saver<HomeArrangement, Boolean>(
    save = { it.editing },
    restore = { editing -> HomeArrangement().apply { this.editing = editing } },
)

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
