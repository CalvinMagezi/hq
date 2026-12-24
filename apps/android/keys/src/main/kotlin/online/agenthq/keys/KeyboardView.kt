package online.agenthq.keys

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.AnimationVector1D
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.windowInsetsPadding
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
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.PointerInputScope
import androidx.compose.ui.input.pointer.changedToDownIgnoreConsumed
import androidx.compose.ui.input.pointer.changedToUpIgnoreConsumed
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

@Composable
internal fun KeyboardView(
    layout: KeyboardLayout,
    strip: Strip,
    onPress: () -> Unit,
    onKey: (Key) -> Unit,
    onRepeat: (Repeat) -> Unit,
    onPick: (Candidate) -> Unit,
    panel: ClipPanel = ClipPanel.None,
    mic: MicKey = MicKey.None,
) {
    val top = if (layout.compact) Tokens.CompactTouchTarget else Tokens.TouchTarget
    val keyHeight = keyHeight(LocalConfiguration.current.screenHeightDp.dp, layout.rows.size, top)
    // Large text makes the words above the keys larger, but a letter only has its key to grow in.
    val density = LocalDensity.current
    val keyDensity = Density(density.density, density.fontScale.coerceAtMost(MAX_KEY_TEXT_SCALE))
    CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) {
        Column(
            // From Android 15 the keyboard's window runs under the navigation bar.
            Modifier.fillMaxWidth().background(Tokens.Ground)
                .windowInsetsPadding(WindowInsets.navigationBars.union(WindowInsets.displayCutout).only(WindowInsetsSides.Horizontal + WindowInsetsSides.Bottom))
                .padding(Tokens.KeyInset),
        ) {
            TopRow(strip, onPick, panel, mic, top, onPress)
            if (panel.clips != null) {
                ClipboardPanel(panel.clips, (keyHeight + Tokens.KeyInset * 2) * layout.rows.size, panel.actions)
            } else {
                CompositionLocalProvider(LocalDensity provides keyDensity) { Keys(layout, keyHeight, onPress, onKey, onRepeat) }
            }
        }
    }
}

/** Keys as tall as they are meant to be, or shorter where they would leave too little of the screen for the text box. */
private fun keyHeight(screen: Dp, rows: Int, top: Dp): Dp {
    val room = screen * MOST_OF_SCREEN - top - Tokens.KeyInset * 4
    return (room / rows - Tokens.KeyInset * 2).coerceIn(Tokens.CompactKeyHeight, Tokens.KeyHeight)
}

@Composable
private fun Keys(layout: KeyboardLayout, height: Dp, onPress: () -> Unit, onKey: (Key) -> Unit, onRepeat: (Repeat) -> Unit) {
    val rows by rememberUpdatedState(layout.rows)
    val press by rememberUpdatedState(onPress)
    val type by rememberUpdatedState(onKey)
    val repeat by rememberUpdatedState(onRepeat)
    val scope = rememberCoroutineScope()
    val glows = remember { HashMap<KeyPosition, Animatable<Float, AnimationVector1D>>() }
    val touches = remember {
        KeyTouches({ rows }, object : KeyTouches.Listener {
            private var held: Job? = null

            override fun landed(at: KeyPosition) {
                press()
                scope.launch { glows[at]?.snapTo(1f) }
            }

            override fun lifted(at: KeyPosition) {
                scope.launch { glows[at]?.animateTo(0f, tween(GLOW_FADE_MS)) }
            }

            override fun type(key: Key) = type(key)

            override fun backspaceHeld(held: Boolean) {
                this.held?.cancel()
                this.held = if (held) scope.launch { repeatDeletes { repeat(it) } } else null
            }
        })
    }
    Column(Modifier.fillMaxWidth().pointerInput(touches) { follow(touches) }) {
        for ((rowIndex, row) in rows.withIndex()) {
            Row(Modifier.fillMaxWidth()) {
                for ((column, key) in row.withIndex()) {
                    val glow = remember(rowIndex, column) { glows.getOrPut(KeyPosition(rowIndex, column)) { Animatable(0f) } }
                    val shift = key.action == KeyAction.SHIFT
                    KeyboardKey(
                        key,
                        look = KeyLook(
                            symbols = layout.page == Page.SYMBOLS,
                            enter = layout.field.enter,
                            shifted = shift && (layout.shifted || layout.capsLock),
                            capsLock = shift && layout.capsLock,
                        ),
                        glow,
                        // The screen reader's way in.
                        click = {
                            press()
                            type(key)
                        },
                        Modifier.weight(key.weight).padding(Tokens.KeyInset).height(height),
                    )
                }
            }
        }
    }
}

private suspend fun repeatDeletes(delete: (Repeat) -> Unit) {
    var count = 1
    while (true) {
        val next = backspaceRepeat(count++)
        delay(next.delayMs)
        delete(next)
    }
}

/** One set of fingers for all the keys: a touch between keys lands, and two thumbs on one key are two presses. */
private suspend fun PointerInputScope.follow(touches: KeyTouches) = awaitPointerEventScope {
    while (true) {
        for (change in awaitPointerEvent().changes) {
            val finger = change.id.value
            val x = change.position.x / size.width
            val y = change.position.y / size.height
            when {
                change.changedToDownIgnoreConsumed() -> touches.down(finger, x, y)
                // Compose reports a touch the system took back as an up that is already used.
                change.changedToUpIgnoreConsumed() -> if (change.isConsumed) touches.cancel(finger) else touches.up(finger, x, y)
            }
            change.consume()
        }
    }
}

/** What changes how a key is drawn, apart from the key itself. */
private data class KeyLook(val symbols: Boolean, val enter: EnterKey, val shifted: Boolean, val capsLock: Boolean)

@Composable
private fun KeyboardKey(
    key: Key,
    look: KeyLook,
    glow: Animatable<Float, AnimationVector1D>,
    click: () -> Unit,
    modifier: Modifier,
) {
    val description = when (key.action) {
        KeyAction.SHIFT -> stringResource(if (look.capsLock) R.string.caps_lock else R.string.shift)
        KeyAction.SWITCH_PAGE -> stringResource(if (look.symbols) R.string.show_letters else R.string.show_symbols)
        KeyAction.BACKSPACE -> stringResource(R.string.backspace)
        KeyAction.ENTER -> stringResource(look.enter.label)
        KeyAction.TEXT -> if (key.label == " ") stringResource(R.string.space) else key.label
    }
    val ink = if (look.shifted) Tokens.Ground else Tokens.Ink
    val icon: (DrawScope.() -> Unit)? = when (key.action) {
        KeyAction.SHIFT -> ({ shiftIcon(ink, filled = look.shifted, locked = look.capsLock) })
        KeyAction.BACKSPACE -> ({ backspaceIcon(ink) })
        KeyAction.ENTER -> ({ enterIcon(look.enter, ink) })
        else -> null
    }
    Box(
        modifier = modifier
            .semantics(mergeDescendants = true) {
                role = Role.Button
                contentDescription = description
                if (key.action == KeyAction.SHIFT) selected = look.shifted
                onClick {
                    click()
                    true
                }
            }
            .clip(RoundedCornerShape(Tokens.SmallRadius))
            .background(if (look.shifted) Tokens.BrandGreen else Tokens.Panel)
            // Read only while drawing, so a tap repaints its own key and recomposes nothing.
            .drawBehind {
                glow(glow.value)
                icon?.invoke(this)
            },
        contentAlignment = Alignment.Center,
    ) {
        if (icon == null && key.label != " ") {
            val size = when {
                key.label.length > 1 -> 17.sp
                key.label in SMALL_MARKS -> 26.sp
                else -> 22.sp
            }
            BasicText(key.label, maxLines = 1, softWrap = false, style = TextStyle(color = ink, fontSize = size))
        }
    }
}

private fun DrawScope.glow(strength: Float) {
    if (strength <= 0f) return
    drawRect(Tokens.BrandGreen, alpha = GLOW_FILL * strength)
    // Half of the stroke falls outside the clip, so this shows as a 2 dp edge.
    drawRoundRect(Tokens.BrandGreen, alpha = strength, cornerRadius = CornerRadius(Tokens.SmallRadius.toPx()), style = Stroke(width = 4.dp.toPx()))
}

private val EnterKey.label: Int
    get() = when (this) {
        EnterKey.NEWLINE -> R.string.enter
        EnterKey.GO -> R.string.enter_go
        EnterKey.SEARCH -> R.string.enter_search
        EnterKey.SEND -> R.string.enter_send
        EnterKey.NEXT -> R.string.enter_next
        EnterKey.DONE -> R.string.enter_done
    }

private const val SMALL_MARKS = ".,'"
private const val MOST_OF_SCREEN = 0.55f
private const val MAX_KEY_TEXT_SCALE = 1.3f
private const val GLOW_FILL = 0.4f
private const val GLOW_FADE_MS = 220

/** The clipboard's side of the keyboard. [clips] is null while the keys are showing. */
internal class ClipPanel(
    val clips: List<Clip>?,
    val offered: Clip?,
    val open: () -> Unit,
    val actions: ClipActions,
) {
    companion object {
        val None = ClipPanel(null, null, {}, ClipActions({}, {}, {}, {}, {}))
    }
}

/** The mic button. [shown] is false in password fields. */
internal class MicKey(val shown: Boolean, val state: VoiceState, val tap: () -> Unit) {
    companion object {
        val None = MicKey(false, VoiceState.Off) {}
    }
}

/** The row above the keys: the clipboard button, then suggestions or the last copy, then the mic. */
@Composable
private fun TopRow(strip: Strip, onPick: (Candidate) -> Unit, panel: ClipPanel, mic: MicKey, height: Dp, onPress: () -> Unit) {
    val half = Tokens.KeyInset
    val button = Modifier.padding(half).size(Tokens.TouchTarget, height).clip(RoundedCornerShape(Tokens.SmallRadius))
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        val label = stringResource(R.string.clipboard)
        Box(
            button.background(Tokens.Panel)
                .clickable(role = Role.Button) {
                    onPress()
                    if (panel.clips == null) panel.open() else panel.actions.close()
                }
                .semantics { contentDescription = label }
                .drawBehind { clipboardIcon(if (panel.clips == null) Tokens.Ink else Tokens.BrandGreen) },
        )
        val offered = panel.offered
        val voice = mic.state
        when {
            voice != VoiceState.Off -> VoiceLine(voice, Modifier.weight(1f).height(height))
            panel.clips != null -> Box(Modifier.weight(1f))
            strip.candidates.all { it.next } && offered != null -> {
                val shown = stringResource(R.string.paste_clip, offered.text.take(60).replace('\n', ' '))
                Box(
                    Modifier.weight(1f).padding(half).height(height)
                        .clip(RoundedCornerShape(Tokens.SmallRadius)).background(Tokens.Panel)
                        .clickable(role = Role.Button) {
                            onPress()
                            panel.actions.paste(offered)
                        }
                        .padding(horizontal = Tokens.Gap),
                    contentAlignment = Alignment.Center,
                ) {
                    BasicText(shown, maxLines = 1, overflow = TextOverflow.Ellipsis, style = TextStyle(color = Tokens.BrandGreen, fontSize = 16.sp))
                }
            }
            strip.visible -> SuggestionStrip(
                strip,
                {
                    onPress()
                    onPick(it)
                },
                height,
                Modifier.weight(1f),
            )
            else -> Box(Modifier.weight(1f))
        }
        if (mic.shown) {
            val listening = voice == VoiceState.Starting || voice == VoiceState.Listening
            val name = stringResource(if (listening) R.string.voice_stop else R.string.voice_start)
            Box(
                button.background(if (voice == VoiceState.Listening) Tokens.BrandGreen else Tokens.Panel)
                    .clickable(role = Role.Button) {
                        onPress()
                        mic.tap()
                    }
                    .semantics { contentDescription = name }
                    .drawBehind { micIcon(if (voice == VoiceState.Listening) Tokens.Ground else Tokens.Ink) },
            )
        }
    }
}

@Composable
private fun VoiceLine(state: VoiceState, modifier: Modifier) {
    val text = when (state) {
        VoiceState.Off -> return
        VoiceState.Starting -> R.string.voice_starting
        VoiceState.Listening -> R.string.voice_listening
        is VoiceState.Problem -> state.message
    }
    // Read out as it changes: someone who cannot see the line needs to know when to speak.
    Box(modifier.padding(horizontal = Tokens.Gap).semantics { liveRegion = LiveRegionMode.Polite }, contentAlignment = Alignment.Center) {
        BasicText(
            stringResource(text),
            maxLines = 2,
            style = TextStyle(color = if (state is VoiceState.Problem) Tokens.Muted else Tokens.BrandGreen, fontSize = 14.sp),
        )
    }
}

@Composable
private fun SuggestionStrip(strip: Strip, onPick: (Candidate) -> Unit, height: Dp, modifier: Modifier) {
    val half = Tokens.KeyInset
    val label = stringResource(R.string.suggestions)
    Row(
        modifier.padding(half).semantics { contentDescription = label },
        horizontalArrangement = Arrangement.spacedBy(half * 2),
    ) {
        for (slot in 0 until 3) {
            val candidate = strip.candidates.getOrNull(slot)
            val slotModifier = Modifier.weight(1f).height(height).clip(RoundedCornerShape(Tokens.SmallRadius))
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
