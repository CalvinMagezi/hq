package online.agenthq.home

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.LocalIndication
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
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.key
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
    feed: HqFeed,
    locked: Boolean,
    drawerOpening: DrawerOpening?,
    setDrawerOpening: (DrawerOpening?) -> Unit,
    hq: HomeHqControls,
    wallpaper: HomeWallpaper,
    returned: HomeReturn,
) {
    val snapshot = repository.snapshot
    val arrangement = rememberSaveable(saver = HomeArrangementSaver) { HomeArrangement() }
    val layoutPages = snapshot?.layout?.pageCount ?: 1
    val visibility = hq.mode.visibility()
    val style = repository.homeStyle
    val minimal = style == HomeStyle.Minimal
    val pager = key(style) {
        rememberPagerState(initialPage = style.startPage) {
            visibility.pagerPages(layoutPages, arrangement.editing, style)
        }
    }
    val actions = rememberHomeActions(repository, arrangement, pager)
    ReturnHome(returned, style, arrangement, pager, actions, snapshot?.layout?.reduceMotion == true)
    val drawerOpen = drawerOpening != null
    val closeDrawer = { setDrawerOpening(null) }
    val openDrawer = { setDrawerOpening(DrawerOpening.BROWSE) }
    val openSearch = { setDrawerOpening(DrawerOpening.SEARCH) }
    BackHandler(drawerOpen || arrangement.editing || (minimal && pager.currentPage == ALL_APPS_PAGE)) {
        when {
            drawerOpen -> closeDrawer()
            arrangement.editing -> actions.finishEditing()
            else -> pager.requestScrollToPage(TODAY_PAGE)
        }
    }

    val appMenu = remember(arrangement, minimal) {
        if (!minimal) null else AppMenuOpener { app, anchor ->
            val frame = arrangement.root?.takeIf { it.isAttached && anchor.isAttached } ?: return@AppMenuOpener
            arrangement.menu = HomePress(HomeTarget(), app, frame.localBoundingBoxOf(anchor).center)
        }
    }
    CompositionLocalProvider(LocalAppMenu provides appMenu, LocalHomeReturns provides returned.times, LocalIndication provides PressWash) {
        Box(
            Modifier.fillMaxSize().then(if (drawerOpen) Modifier.background(Tokens.Ground) else Modifier).semantics { testTagsAsResourceId = true }.homeGestures(
                arrangement,
                begin = { at ->
                    if (!minimal || (!drawerOpen && pager.currentPage == TODAY_PAGE)) {
                        beginHomePress(at, arrangement, snapshot, pager.currentPage.toHomePage(), drawerOpen)
                    }
                },
                closeDrawer = closeDrawer,
                drop = actions::drop,
                dropWidget = actions::dropWidget,
            ),
        ) {
            val swipeEnabled = !drawerOpen && !arrangement.holdingIcon &&
                if (minimal) pager.currentPage == TODAY_PAGE else pager.currentPage != TODAY_PAGE
            val swipe = if (swipeEnabled) Modifier.openOnSwipe(openDrawer) else Modifier
            Column(Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.safeDrawing)
                .padding(horizontal = Tokens.Inset).then(swipe)) {
                if (!minimal || hq.acting) ActingChipSlot(hq.acting, hq.onStop)
                if (drawerOpening != null) {
                    AppDrawer(
                        (snapshot ?: repository.early)?.apps.orEmpty(), arrangement, feed.state, locked, drawerOpening, style,
                        snapshot?.layout?.reduceMotion == true, actions.rankedApps, closeDrawer, actions::launch,
                        loading = snapshot == null,
                    )
                } else {
                    HomePages(snapshot, repository.early, feed, locked, pager, arrangement, actions, openDrawer, openSearch, widgets, hq, wallpaper)
                }
            }
            DraggedHomeIcon(arrangement)
            DraggedHomeWidget(arrangement)
            arrangement.menu?.let { HomeAppMenu(it, arrangement, actions, snapshot?.layout?.reduceMotion == true) }
        }
    }
    if (!minimal) {
        val visiblePages = visibility.visibleHomePages(layoutPages, style)
        FlipPageAtEdge(arrangement, pager, visiblePages)
        ShowAddedWidgetPage(widgets, pager, visiblePages)
    }
}

/** How often the home button has brought home back, and whether home was already in front the last time. */
internal data class HomeReturn(val times: Int = 0, val alreadyHome: Boolean = false)

internal val LocalHomeReturns = compositionLocalOf { 0 }

/**
 * Pressing home puts the menu and editing away. The Minimal home always comes back on Today; the Classic one
 * keeps the page an app was opened from, and goes to its first page only when home was already in front.
 */
@Composable
private fun ReturnHome(
    returned: HomeReturn,
    style: HomeStyle,
    arrangement: HomeArrangement,
    pager: PagerState,
    actions: HomeActions,
    reduceMotion: Boolean,
) {
    // Not again for a press already answered, when the style changes or the screen is built anew.
    var answered by rememberSaveable { mutableStateOf(returned.times) }
    LaunchedEffect(returned) {
        if (returned.times == answered) return@LaunchedEffect
        answered = returned.times
        arrangement.menu = null
        if (arrangement.editing) actions.finishEditing()
        if (style != HomeStyle.Minimal && !returned.alreadyHome) return@LaunchedEffect
        if (returned.alreadyHome && !reduceMotion) pager.animateScrollToPage(style.startPage)
        else pager.scrollToPage(style.startPage)
    }
}

@Composable
private fun ShowAddedWidgetPage(widgets: HomeWidgetHost, pager: PagerState, visiblePages: Int) {
    val addedPage = widgets.addedPage
    LaunchedEffect(addedPage, visiblePages) {
        if (addedPage != null) {
            val last = visiblePages.toPagerPage() - 1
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
