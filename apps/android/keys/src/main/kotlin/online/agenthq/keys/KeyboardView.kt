package online.agenthq.keys

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

@Composable
internal fun KeyboardView(
    layout: KeyboardLayout,
    strip: Strip,
    onPress: () -> Unit,
    onKey: (KeyPosition) -> Unit,
    onRepeat: (Repeat) -> Unit,
    onPick: (Candidate) -> Unit,
) {
    val half = Tokens.Gap / 4
    val press by rememberUpdatedState(onPress)
    val type by rememberUpdatedState(onKey)
    val repeat by rememberUpdatedState(onRepeat)
    val rollover = remember { Rollover { type(it) } }
    CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) {
        Column(modifier = Modifier.fillMaxWidth().background(Tokens.Ground).padding(half)) {
            if (strip.visible) SuggestionStrip(strip, onPick)
            for ((rowIndex, row) in layout.rows().withIndex()) {
                Row(Modifier.fillMaxWidth()) {
                    for ((column, key) in row.withIndex()) {
                        val position = KeyPosition(rowIndex, column)
                        // The touch area covers the gap around the key, so a tap between two keys still lands.
                        val touch = TouchActions(
                            down = {
                                press()
                                if (key.action == KeyAction.BACKSPACE) {
                                    rollover.flush()
                                    type(position)
                                } else {
                                    rollover.down(position)
                                }
                            },
                            up = { rollover.up(position) },
                            cancel = { rollover.cancel(position) },
                            repeat = if (key.action == KeyAction.BACKSPACE) ({ repeat(it) }) else null,
                            click = {
                                press()
                                type(position)
                            },
                        )
                        KeyboardKey(key, layout, Modifier.weight(key.weight), touch, half)
                    }
                }
            }
        }
    }
}

/** What a key does with a finger. [click] is the screen reader's way in. */
private data class TouchActions(
    val down: () -> Unit,
    val up: () -> Unit,
    val cancel: () -> Unit,
    val repeat: ((Repeat) -> Unit)?,
    val click: () -> Unit,
)

@Composable
private fun KeyboardKey(key: Key, layout: KeyboardLayout, modifier: Modifier, touch: TouchActions, inset: Dp) {
    val isShift = key.action == KeyAction.SHIFT
    val highlighted = isShift && (layout.shifted || layout.capsLock)
    val actions by rememberUpdatedState(touch)
    val scope = rememberCoroutineScope()
    // Read only while drawing, so a tap repaints its own key and recomposes nothing.
    val glow = remember { Animatable(0f) }
    val description = when (key.action) {
        KeyAction.SHIFT -> stringResource(if (layout.capsLock) R.string.caps_lock else R.string.shift)
        KeyAction.SWITCH_PAGE -> stringResource(if (layout.symbols) R.string.show_letters else R.string.show_symbols)
        KeyAction.BACKSPACE -> stringResource(R.string.backspace)
        KeyAction.ENTER -> stringResource(R.string.enter)
        KeyAction.TEXT -> if (key.label == " ") stringResource(R.string.space) else key.label
    }
    Box(
        modifier = modifier
            .pointerInput(Unit) {
                awaitEachGesture {
                    awaitFirstDown()
                    actions.down()
                    scope.launch { glow.snapTo(1f) }
                    val held = actions.repeat?.let { again ->
                        scope.launch {
                            var count = 1
                            while (isActive) {
                                val next = backspaceRepeat(count++)
                                delay(next.delayMs)
                                again(next)
                            }
                        }
                    }
                    try {
                        if (waitForUpOrCancellation() != null) actions.up() else actions.cancel()
                    } finally {
                        held?.cancel()
                        scope.launch { glow.animateTo(0f, tween(GLOW_FADE_MS)) }
                    }
                }
            }
            .semantics(mergeDescendants = true) {
                role = Role.Button
                contentDescription = description
                if (isShift) selected = highlighted
                onClick {
                    actions.click()
                    true
                }
            }
            .padding(inset)
            .heightIn(min = Tokens.KeyHeight)
            .fillMaxWidth()
            .clip(RoundedCornerShape(Tokens.SmallRadius))
            .background(if (highlighted) Tokens.BrandGreen else Tokens.Panel)
            .drawBehind {
                val strength = glow.value
                if (strength > 0f) {
                    drawRect(Tokens.BrandGreen, alpha = GLOW_FILL * strength)
                    drawRoundRect(
                        Tokens.BrandGreen,
                        alpha = strength,
                        cornerRadius = CornerRadius(Tokens.SmallRadius.toPx()),
                        // Half of a stroke falls outside the clip, so this shows as a 2 dp edge.
                        style = Stroke(width = 4.dp.toPx()),
                    )
                }
            },
        contentAlignment = Alignment.Center,
    ) {
        BasicText(key.label, style = TextStyle(color = if (highlighted) Tokens.Ground else Tokens.Ink, fontSize = 20.sp))
    }
}

private const val GLOW_FILL = 0.4f
private const val GLOW_FADE_MS = 220

@Composable
private fun SuggestionStrip(strip: Strip, onPick: (Candidate) -> Unit) {
    val half = Tokens.Gap / 4
    val label = stringResource(R.string.suggestions)
    Row(
        Modifier.fillMaxWidth().padding(half).semantics { contentDescription = label },
        horizontalArrangement = Arrangement.spacedBy(half * 2),
    ) {
        for (slot in 0 until 3) {
            val candidate = strip.candidates.getOrNull(slot)
            val slotModifier = Modifier.weight(1f).heightIn(min = Tokens.TouchTarget).clip(RoundedCornerShape(Tokens.SmallRadius))
            if (candidate == null) {
                Box(slotModifier)
            } else {
                val shown = if (candidate.typed) "\"${candidate.text}\"" else candidate.text
                Box(
                    modifier = slotModifier.background(Tokens.Panel)
                        .clickable(role = Role.Button, onClick = { onPick(candidate) })
                        .semantics { contentDescription = shown },
                    contentAlignment = Alignment.Center,
                ) {
                    // Green marks the word the next space will put in.
                    val color = when {
                        candidate.typed -> Tokens.Muted
                        candidate.text == strip.autoCorrect -> Tokens.BrandGreen
                        else -> Tokens.Ink
                    }
                    BasicText(
                        shown,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.padding(horizontal = Tokens.Gap),
                        style = TextStyle(color = color, fontSize = 18.sp),
                    )
                }
            }
        }
    }
}
