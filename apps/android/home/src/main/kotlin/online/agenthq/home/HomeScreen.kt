package online.agenthq.home

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.draw.clip
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.sp
import androidx.core.graphics.drawable.toBitmap

private const val PAGE_CAPACITY = HOME_COLUMNS * HOME_ROWS

@Composable
internal fun HomeScreen(
    snapshot: LauncherSnapshot?,
    state: HqState?,
    locked: Boolean,
    drawerOpen: Boolean,
    setDrawerOpen: (Boolean) -> Unit,
    launch: (LaunchableApp) -> Unit,
) {
    val pages = remember(snapshot) { snapshot?.layout?.grid.orEmpty().chunked(PAGE_CAPACITY) }
    val pager = rememberPagerState { pages.size.coerceAtLeast(1) }
    val drawerLabel = stringResource(R.string.open_all_apps)
    val swipe = if (drawerOpen) Modifier else Modifier.openOnSwipe(setDrawerOpen)
    BackHandler(drawerOpen) { setDrawerOpen(false) }
    Column(
        Modifier.fillMaxSize().background(Tokens.Ground).windowInsetsPadding(WindowInsets.safeDrawing)
            .padding(horizontal = Tokens.Inset).then(swipe),
    ) {
        if (drawerOpen) {
            AppDrawer(snapshot?.apps.orEmpty(), { setDrawerOpen(false) }, launch)
            return@Column
        }
        HorizontalPager(
            state = pager,
            modifier = Modifier.weight(1f).fillMaxWidth()
                .semantics {
                    customActions = listOf(CustomAccessibilityAction(drawerLabel) {
                        setDrawerOpen(true)
                        true
                    })
                },
        ) { page ->
            val hq = snapshot?.apps?.firstOrNull { it.packageName == HQ_PACKAGE }
            val apps = pages.getOrNull(page).orEmpty().map { snapshot?.byId?.get(it) }
            Column(Modifier.fillMaxSize()) {
                if (page == 0 && state != null) HqStrip(state, locked, hq?.let { { launch(it) } })
                HomeGrid(apps, Modifier.weight(1f), launch)
            }
        }
        PageDots(pager.currentPage, pager.pageCount)
        AppRow(snapshot?.layout?.dock.orEmpty().map { snapshot?.byId?.get(it) }, DOCK_SLOTS, launch, dock = true)
    }
}

private fun Modifier.openOnSwipe(setDrawerOpen: (Boolean) -> Unit): Modifier = pointerInput(Unit) {
    val threshold = Tokens.SwipeDistance.toPx()
    var distance = 0f
    detectVerticalDragGestures(
        onDragStart = { distance = 0f },
        onVerticalDrag = { _, delta -> distance += delta },
        onDragEnd = { if (distance <= -threshold) setDrawerOpen(true) },
    )
}

@Composable
private fun HomeGrid(apps: List<LaunchableApp?>, modifier: Modifier, launch: (LaunchableApp) -> Unit) {
    Column(modifier, verticalArrangement = Arrangement.SpaceEvenly) {
        repeat(HOME_ROWS) { row ->
            val start = row * HOME_COLUMNS
            AppRow(apps.drop(start).take(HOME_COLUMNS), HOME_COLUMNS, launch)
        }
    }
}

@Composable
private fun AppRow(
    apps: List<LaunchableApp?>,
    columns: Int,
    launch: (LaunchableApp) -> Unit,
    dock: Boolean = false,
) {
    val height = if (dock) Tokens.TouchTarget else Tokens.TileHeight
    Row(Modifier.fillMaxWidth().heightIn(min = height), verticalAlignment = Alignment.CenterVertically) {
        repeat(columns) { slot ->
            Box(Modifier.weight(1f), contentAlignment = Alignment.Center) {
                apps.getOrNull(slot)?.let { AppTile(it, dock) { launch(it) } }
            }
        }
    }
}

@Composable
private fun PageDots(page: Int, count: Int) {
    val description = stringResource(R.string.page_indicator, page + 1, count)
    Row(
        Modifier.fillMaxWidth().padding(vertical = Tokens.Gap).semantics { contentDescription = description },
        horizontalArrangement = Arrangement.spacedBy(Tokens.Gap, Alignment.CenterHorizontally),
    ) {
        repeat(count) { index ->
            Box(Modifier.size(Tokens.Indicator).background(if (index == page) Tokens.BrandBlue else Tokens.Hairline, CircleShape))
        }
    }
}

@Composable
private fun AppDrawer(apps: List<LaunchableApp>, close: () -> Unit, launch: (LaunchableApp) -> Unit) {
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        BasicText(stringResource(R.string.all_apps), modifier = Modifier.weight(1f), style = TextStyle(color = Tokens.Ink, fontSize = 20.sp))
        HomeButton(stringResource(R.string.close_all_apps), close)
    }
    LazyVerticalGrid(
        columns = GridCells.Fixed(HOME_COLUMNS),
        modifier = Modifier.fillMaxSize(),
        verticalArrangement = Arrangement.spacedBy(Tokens.Gap),
    ) {
        items(apps, key = LaunchableApp::id) { app ->
            AppTile(app, dock = false) {
                launch(app)
                close()
            }
        }
    }
}

@Composable
private fun AppTile(app: LaunchableApp, dock: Boolean, onClick: () -> Unit) {
    val density = LocalDensity.current
    val iconSize = if (dock) Tokens.DockIcon else Tokens.AppIcon
    val pixels = with(density) { iconSize.roundToPx() }
    val bitmap = remember(app, pixels) {
        runCatching { app.info.getBadgedIcon(density.densityDpi()).toBitmap(pixels, pixels).asImageBitmap() }.getOrNull()
    }
    Column(
        Modifier.fillMaxWidth().heightIn(min = if (dock) Tokens.TouchTarget else Tokens.TileHeight)
            .clip(RoundedCornerShape(Tokens.SmallRadius)).clickable(role = Role.Button, onClick = onClick),
        verticalArrangement = Arrangement.Center,
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        if (bitmap != null) Image(bitmap, if (dock) app.label else null, Modifier.size(iconSize))
        if (!dock || bitmap == null) {
            BasicText(
                app.label,
                style = TextStyle(color = Tokens.Ink, fontSize = 12.sp, textAlign = TextAlign.Center),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

private fun androidx.compose.ui.unit.Density.densityDpi(): Int =
    (density * android.util.DisplayMetrics.DENSITY_DEFAULT).toInt()

@Composable
internal fun HomeButton(label: String, onClick: () -> Unit) {
    Box(
        Modifier.heightIn(min = Tokens.TouchTarget).clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = Tokens.Inset),
        contentAlignment = Alignment.Center,
    ) {
        BasicText(label, style = TextStyle(color = Tokens.Ink, fontSize = 16.sp))
    }
}
