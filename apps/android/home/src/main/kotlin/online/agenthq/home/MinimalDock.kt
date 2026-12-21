@file:OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)

package online.agenthq.home

import androidx.compose.foundation.Image
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.sp

/** Opens the app menu from a long press. Only the Minimal home provides one. */
internal fun interface AppMenuOpener {
    fun open(app: LaunchableApp, anchor: LayoutCoordinates)
}

internal val LocalAppMenu = compositionLocalOf<AppMenuOpener?> { null }

/** Tap opens the app. Where a menu is provided, a long press opens it too. */
@Composable
internal fun Modifier.appActions(app: LaunchableApp, click: () -> Unit): Modifier {
    val opener = LocalAppMenu.current ?: return clickable(role = Role.Button, onClick = click)
    val menuLabel = stringResource(R.string.open_app_menu)
    var anchor by remember { mutableStateOf<LayoutCoordinates?>(null) }
    return onGloballyPositioned { anchor = it }.combinedClickable(
        role = Role.Button,
        onLongClickLabel = menuLabel,
        onLongClick = { anchor?.let { opener.open(app, it) } },
        onClick = click,
    )
}

/**
 * The bottom strip of the Minimal home. HQ stays fixed at the left, and only the favourites to its
 * right scroll.
 */
@Composable
internal fun MinimalDock(
    hqApp: LaunchableApp?,
    favourites: List<LaunchableApp>,
    launch: (LaunchableApp) -> Unit,
) {
    Row(Modifier.fillMaxWidth().testTag("home-dock"), verticalAlignment = Alignment.CenterVertically) {
        if (hqApp != null) {
            DockIcon(hqApp, Modifier.testTag("home-dock-hq")) { launch(hqApp) }
            Spacer(Modifier.width(Tokens.Gap))
        }
        Row(
            Modifier.weight(1f).horizontalScroll(rememberScrollState()).testTag("home-favourites"),
            horizontalArrangement = Arrangement.spacedBy(Tokens.Gap),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            favourites.forEach { app -> key(app.id) { DockIcon(app, Modifier.appActions(app) { launch(app) }) } }
        }
    }
}

@Composable
private fun DockIcon(app: LaunchableApp, modifier: Modifier, click: (() -> Unit)? = null) {
    val bitmap = rememberAppIcon(app)
    val tap = if (click != null) Modifier.clickable(role = Role.Button, onClick = click) else Modifier
    Box(
        modifier.size(Tokens.TouchTarget).clip(RoundedCornerShape(Tokens.SmallRadius)).then(tap),
        contentAlignment = Alignment.Center,
    ) {
        if (bitmap != null) {
            Image(bitmap, app.label, Modifier.size(Tokens.DockIcon))
        } else {
            BasicText(
                app.label,
                style = TextStyle(fontFamily = Tokens.Font, color = Tokens.Ink, fontSize = 10.sp, textAlign = TextAlign.Center),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}
