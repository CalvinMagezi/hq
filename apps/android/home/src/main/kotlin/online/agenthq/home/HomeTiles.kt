package online.agenthq.home

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.absoluteOffset
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.onLongClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlin.math.roundToInt

/** A screen whose short side is at least this is a tablet. */
private const val TABLET_FROM_DP = 600
private val DrawerCell = 112.dp

@Composable
internal fun HomeRow(
    snapshot: LauncherSnapshot?,
    cells: List<HomeCell>,
    arrangement: HomeArrangement,
    tilt: () -> Float,
    launch: (LaunchableApp) -> Unit,
    modifier: Modifier = Modifier,
) {
    val dock = cells.first() is HomeCell.Dock
    val height = if (dock) Tokens.TouchTarget else Tokens.TileHeight
    Row(modifier.fillMaxWidth().heightIn(min = height), verticalAlignment = Alignment.CenterVertically) {
        cells.forEachIndexed { index, cell ->
            val app = snapshot?.layout?.get(cell)?.let(snapshot.byId::get)
            val track = Modifier.weight(1f)
            val tile = if (dock) track else track.fillMaxHeight()
            HomeTileCell(cell, app, arrangement, if (index % 2 == 0) 1 else -1, tilt, launch, tile)
        }
    }
}

@Composable
private fun HomeTileCell(
    cell: HomeCell,
    app: LaunchableApp?,
    arrangement: HomeArrangement,
    direction: Int,
    tilt: () -> Float,
    launch: (LaunchableApp) -> Unit,
    modifier: Modifier,
) {
    val dock = cell is HomeCell.Dock
    val height = if (dock) Tokens.TouchTarget else Tokens.TileHeight
    val target = HomeTarget(cell = cell)
    Box(modifier.heightIn(min = height).homeTarget(arrangement, target), contentAlignment = Alignment.Center) {
        if (app == null || arrangement.dragged?.target == target) return@Box
        val actions = Modifier.tileActions({ launch(app) }) {
            arrangement.bounds(target)?.let { arrangement.menu = HomePress(target, app, it.center) }
        }
        AppTile(app, dock, actions.graphicsLayer { rotationZ = direction * tilt() })
    }
}

@Composable
internal fun AppDrawerGrid(
    apps: List<LaunchableApp>,
    arrangement: HomeArrangement,
    close: () -> Unit,
    launch: (LaunchableApp) -> Unit,
) {
    LazyVerticalGrid(
        columns = if (LocalConfiguration.current.smallestScreenWidthDp >= TABLET_FROM_DP) GridCells.Adaptive(DrawerCell) else GridCells.Fixed(HOME_COLUMNS),
        modifier = Modifier.fillMaxSize(),
        userScrollEnabled = !arrangement.holdingIcon,
        verticalArrangement = Arrangement.spacedBy(Tokens.Gap),
    ) {
        items(apps, key = LaunchableApp::id) { app ->
            val target = HomeTarget(drawerId = app.id)
            val modifier = Modifier.homeTarget(arrangement, target).tileActions({
                launch(app)
                close()
            })
            AppTile(app, dock = false, modifier)
        }
    }
}

@Composable
private fun Modifier.tileActions(click: () -> Unit, menu: (() -> Unit)? = null): Modifier {
    val onTap = rememberUpdatedState(click)
    val menuLabel = stringResource(R.string.open_app_menu)
    return clip(RoundedCornerShape(Tokens.SmallRadius)).semantics(mergeDescendants = true) {
        role = Role.Button
        onClick { click(); true }
        if (menu != null) onLongClick(menuLabel) { menu(); true }
    }.pointerInput(Unit) {
        awaitEachGesture {
            val down = awaitFirstDown()
            val up = waitForUpOrCancellation() ?: return@awaitEachGesture
            if (up.uptimeMillis - down.uptimeMillis < viewConfiguration.longPressTimeoutMillis) {
                up.consume()
                onTap.value()
            }
        }
    }
}

@Composable
private fun AppTile(app: LaunchableApp, dock: Boolean, modifier: Modifier) {
    Column(
        modifier.fillMaxWidth().heightIn(min = if (dock) Tokens.TouchTarget else Tokens.TileHeight),
        verticalArrangement = Arrangement.Center,
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        val hasIcon = appIcon(app, dock, if (dock) app.label else null)
        if (!dock || !hasIcon) {
            BasicText(
                app.label,
                style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Ink, fontSize = 12.sp, textAlign = TextAlign.Center),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
private fun appIcon(app: LaunchableApp, dock: Boolean, description: String?): Boolean {
    val size = if (dock) Tokens.DockIcon else Tokens.AppIcon
    val bitmap = rememberAppIcon(app) ?: return false
    Image(bitmap, description, Modifier.size(size).notifiedDot(app.packageName))
    return true
}

@Composable
internal fun rememberAppIcon(app: LaunchableApp): ImageBitmap? {
    val renderer = LocalHomeIcons.current
    return remember(app, renderer) { renderer.bitmapFor(app)?.asImageBitmap() }
}

@Composable
internal fun DraggedHomeIcon(arrangement: HomeArrangement) {
    val app = arrangement.dragged?.app ?: return
    val radius = with(LocalDensity.current) { Tokens.TouchTarget.toPx() / 2 }
    Box(
        Modifier.absoluteOffset {
            IntOffset((arrangement.position.x - radius).roundToInt(), (arrangement.position.y - radius).roundToInt())
        }.size(Tokens.TouchTarget).background(Tokens.Panel, CircleShape),
        contentAlignment = Alignment.Center,
    ) {
        if (!appIcon(app, dock = false, description = null)) {
            BasicText(app.label, style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Ink, fontSize = 12.sp), maxLines = 1)
        }
    }
}

@Composable
internal fun PageDots(page: Int, count: Int) {
    val description = if (page == TODAY_PAGE) stringResource(R.string.today)
        else stringResource(R.string.page_indicator, page, count.toHomePage())
    val indices = 0 until count
    val order = if (LocalLayoutDirection.current == LayoutDirection.Rtl) indices.reversed() else indices
    Row(
        Modifier.fillMaxWidth().padding(vertical = Tokens.Gap).semantics { contentDescription = description },
        horizontalArrangement = Arrangement.spacedBy(Tokens.Gap, Alignment.CenterHorizontally),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        for (index in order) {
            val size = if (index == TODAY_PAGE) Tokens.TodayIndicator else Tokens.Indicator
            val color = if (index == page) Tokens.BrandBlue else if (index == TODAY_PAGE) Tokens.Muted else Tokens.Hairline
            Box(Modifier.size(size).background(color, CircleShape))
        }
    }
}

@Composable
internal fun HomeButton(
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
) {
    Box(
        modifier.sizeIn(minWidth = Tokens.TouchTarget, minHeight = Tokens.TouchTarget)
            .clip(RoundedCornerShape(Tokens.SmallRadius))
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick).padding(horizontal = Tokens.Inset),
        contentAlignment = Alignment.Center,
    ) {
        BasicText(label, style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Ink, fontSize = 16.sp))
    }
}
