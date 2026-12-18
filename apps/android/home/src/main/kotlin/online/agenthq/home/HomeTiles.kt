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
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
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
import androidx.compose.ui.unit.sp
import androidx.core.graphics.drawable.toBitmap
import kotlin.math.roundToInt

@Composable
internal fun HomeGrid(
    page: Int,
    snapshot: LauncherSnapshot?,
    modifier: Modifier,
    arrangement: HomeArrangement,
    tilt: () -> Float,
    launch: (LaunchableApp) -> Unit,
) {
    val background = HomeTarget(emptyPage = page)
    Column(modifier.fillMaxWidth().homeTarget(arrangement, background), verticalArrangement = Arrangement.SpaceEvenly) {
        repeat(HOME_ROWS) { row ->
            val cells = List(HOME_COLUMNS) { column -> HomeCell.Grid(page, row * HOME_COLUMNS + column) }
            HomeRow(snapshot, cells, arrangement, tilt, launch)
        }
    }
}

@Composable
internal fun HomeRow(
    snapshot: LauncherSnapshot?,
    cells: List<HomeCell>,
    arrangement: HomeArrangement,
    tilt: () -> Float,
    launch: (LaunchableApp) -> Unit,
) {
    val dock = cells.first() is HomeCell.Dock
    val height = if (dock) Tokens.TouchTarget else Tokens.TileHeight
    Row(Modifier.fillMaxWidth().heightIn(min = height), verticalAlignment = Alignment.CenterVertically) {
        cells.forEachIndexed { index, cell ->
            val app = snapshot?.layout?.get(cell)?.let(snapshot.byId::get)
            HomeTileCell(cell, app, arrangement, if (index % 2 == 0) 1 else -1, tilt, launch, Modifier.weight(1f))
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
internal fun AppDrawer(
    apps: List<LaunchableApp>,
    arrangement: HomeArrangement,
    close: () -> Unit,
    launch: (LaunchableApp) -> Unit,
) {
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        BasicText(stringResource(R.string.all_apps), modifier = Modifier.weight(1f), style = TextStyle(color = Tokens.Ink, fontSize = 20.sp))
        HomeButton(stringResource(R.string.close_all_apps), close)
    }
    LazyVerticalGrid(
        columns = GridCells.Fixed(HOME_COLUMNS),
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
        val hasIcon = AppIcon(app, dock, if (dock) app.label else null)
        if (!dock || !hasIcon) {
            BasicText(
                app.label,
                style = TextStyle(color = Tokens.Ink, fontSize = 12.sp, textAlign = TextAlign.Center),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
private fun AppIcon(app: LaunchableApp, dock: Boolean, description: String?): Boolean {
    val density = LocalDensity.current
    val size = if (dock) Tokens.DockIcon else Tokens.AppIcon
    val pixels = with(density) { size.roundToPx() }
    val dpi = (density.density * android.util.DisplayMetrics.DENSITY_DEFAULT).toInt()
    val bitmap = remember(app, pixels, dpi) {
        runCatching { app.info.getBadgedIcon(dpi).toBitmap(pixels, pixels).asImageBitmap() }.getOrNull()
    } ?: return false
    Image(bitmap, description, Modifier.size(size))
    return true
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
        if (!AppIcon(app, dock = false, description = null)) {
            BasicText(app.label, style = TextStyle(color = Tokens.Ink, fontSize = 12.sp), maxLines = 1)
        }
    }
}

@Composable
internal fun PageDots(page: Int, count: Int) {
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
internal fun HomeButton(label: String, onClick: () -> Unit, modifier: Modifier = Modifier) {
    Box(
        modifier.sizeIn(minWidth = Tokens.TouchTarget, minHeight = Tokens.TouchTarget)
            .clickable(role = Role.Button, onClick = onClick).padding(horizontal = Tokens.Inset),
        contentAlignment = Alignment.Center,
    ) {
        BasicText(label, style = TextStyle(color = Tokens.Ink, fontSize = 16.sp))
    }
}
