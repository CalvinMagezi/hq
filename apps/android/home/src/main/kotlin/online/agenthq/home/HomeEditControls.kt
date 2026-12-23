package online.agenthq.home

import android.content.ContentResolver
import android.database.ContentObserver
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics

private const val WIGGLE_DEGREES = 2f
private const val WIGGLE_HALF_CYCLE_MS = 150

@Composable
internal fun homeWiggle(enabled: Boolean): () -> Float {
    if (!enabled || !systemAllowsMotion()) return { 0f }
    val transition = rememberInfiniteTransition(label = "homeWiggle")
    val angle = transition.animateFloat(
        initialValue = -WIGGLE_DEGREES,
        targetValue = WIGGLE_DEGREES,
        animationSpec = infiniteRepeatable(tween(WIGGLE_HALF_CYCLE_MS), RepeatMode.Reverse),
        label = "iconRotation",
    )
    return { angle.value }
}

@Composable
private fun systemAllowsMotion(): Boolean {
    val resolver = LocalContext.current.contentResolver
    val enabled = remember(resolver) { mutableStateOf(animatorEnabled(resolver)) }
    DisposableEffect(resolver) {
        val observer = object : ContentObserver(Handler(Looper.getMainLooper())) {
            override fun onChange(selfChange: Boolean) {
                enabled.value = animatorEnabled(resolver)
            }
        }
        resolver.registerContentObserver(Settings.Global.getUriFor(Settings.Global.ANIMATOR_DURATION_SCALE), false, observer)
        enabled.value = animatorEnabled(resolver)
        onDispose { resolver.unregisterContentObserver(observer) }
    }
    return enabled.value
}

private fun animatorEnabled(resolver: ContentResolver): Boolean =
    Settings.Global.getFloat(resolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) != 0f

@Composable
internal fun HomeEditButtons(actions: HomeActions, addWidget: (() -> Unit)?, wallpaper: HomeWallpaper) {
    val view = LocalView.current
    val styleLabel = when (actions.iconStyle) {
        IconStyle.System -> R.string.icon_style_system
        IconStyle.Squircle -> R.string.icon_style_squircle
        IconStyle.Themed -> R.string.icon_style_themed
        IconStyle.Hq -> R.string.icon_style_hq
    }
    FlowRow(
        Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(Tokens.Gap, Alignment.CenterHorizontally),
        verticalArrangement = Arrangement.spacedBy(Tokens.Gap),
    ) {
        // First, so the way out is always in the same place.
        HomeButton(
            stringResource(R.string.edit_done), actions::finishEditing,
            Modifier.clip(CircleShape).background(Tokens.Panel).border(Tokens.PanelBorder, Tokens.Ink, CircleShape),
        )
        if (addWidget != null) HomeButton(stringResource(R.string.add_widget), addWidget, pillModifier())
        HomeButton(
            stringResource(R.string.apply_wallpaper, stringResource(wallpaper.nextPreset.label)),
            { wallpaper.applyNext(view.context.applicationContext, view.display) },
            pillModifier(),
            enabled = !wallpaper.applying,
        )
        val layout = if (actions.homeStyle == HomeStyle.Minimal) R.string.layout_minimal else R.string.layout_classic
        HomeButton(
            stringResource(R.string.home_style, stringResource(layout)),
            actions::toggleHomeStyle,
            pillModifier(),
        )
        val label = stringResource(R.string.icon_style, stringResource(styleLabel))
        HomeButton(label, actions::cycleIconStyle, pillModifier())
        if (actions.homeStyle == HomeStyle.Minimal) {
            TodayWidgetToggles(actions.todayWidgets, actions::toggleTodayWidget)
        }
    }
}

@Composable
internal fun AddHomePage(add: () -> Unit, modifier: Modifier = Modifier) {
    val description = stringResource(R.string.add_home_page)
    Box(modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
        HomeButton(stringResource(R.string.add_page), add, pillModifier().semantics { contentDescription = description })
    }
}

private fun pillModifier(): Modifier = Modifier.clip(CircleShape).background(Tokens.Panel)
