package online.agenthq.keys

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.AnimationVector1D
import androidx.compose.animation.core.Easing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.LocalIndication
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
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
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.TextAutoSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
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
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.onLongClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlin.math.floor
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

@Composable
internal fun KeyboardView(
    layout: KeyboardLayout,
    strip: () -> Strip,
    onPress: () -> Unit,
    onKey: (Key) -> Unit,
    onRepeat: (Repeat) -> Unit,
    onPick: (Candidate) -> Unit,
    panel: ClipPanel = ClipPanel.None,
    mic: MicKey = MicKey.None,
    cursor: CursorSlide = CursorSlide.None,
) {
    val top = if (layout.compact) Tokens.CompactTouchTarget else Tokens.TouchTarget
    val tallest = if (layout.tablet) Tokens.TabletKeyHeight else Tokens.KeyHeight
    val keyHeight = keyHeight(LocalConfiguration.current.screenHeightDp.dp, layout.rows.size, top, tallest)
    // Large text makes the words above the keys larger, but a letter only has its key to grow in.
    val density = LocalDensity.current
    val keyDensity = Density(density.density, density.fontScale.coerceAtMost(MAX_KEY_TEXT_SCALE))
    CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr, LocalIndication provides PressWash) {
        Column(
            // From Android 15 the keyboard's window runs under the navigation bar.
            Modifier.fillMaxWidth().background(Tokens.Ground)
                .drawBehind { horizon() }
                .windowInsetsPadding(WindowInsets.navigationBars.union(WindowInsets.displayCutout).only(WindowInsetsSides.Horizontal + WindowInsetsSides.Bottom))
                .padding(Tokens.KeyInset),
        ) {
            TopRow(strip, onPick, panel, mic, top, onPress)
            if (panel.clips != null) {
                ClipboardPanel(panel.clips, (keyHeight + Tokens.KeyInset * 2) * layout.rows.size, panel.actions)
            } else {
                val pad = layout.tablet && layout.page == Page.PAD
                val width = if (pad) Modifier.widthIn(max = Tokens.PadWidth) else Modifier
                Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                    CompositionLocalProvider(LocalDensity provides keyDensity) { Keys(layout, keyHeight, onPress, onKey, onRepeat, cursor, width) }
                }
            }
        }
    }
}

/** Keys as tall as they are meant to be, or shorter where they would leave too little of the screen for the text box. */
private fun keyHeight(screen: Dp, rows: Int, top: Dp, tallest: Dp): Dp {
    val room = screen * MOST_OF_SCREEN - top - Tokens.KeyInset * 4
    return (room / rows - Tokens.KeyInset * 2).coerceIn(Tokens.CompactKeyHeight, tallest)
}

@Composable
private fun Keys(
    layout: KeyboardLayout,
    height: Dp,
    onPress: () -> Unit,
    onKey: (Key) -> Unit,
    onRepeat: (Repeat) -> Unit,
    cursor: CursorSlide,
    modifier: Modifier,
) {
    val rows by rememberUpdatedState(layout.rows)
    val press by rememberUpdatedState(onPress)
    val type by rememberUpdatedState(onKey)
    val repeat by rememberUpdatedState(onRepeat)
    val arrows by rememberUpdatedState(cursor)
    var sliding by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val glows = remember { HashMap<KeyPosition, Animatable<Float, AnimationVector1D>>() }
    val touches = remember {
        lateinit var made: KeyTouches
        made = KeyTouches({ rows }, object : KeyTouches.Listener {
            private var held: Job? = null
            private var hold: Job? = null

            override fun landed(at: KeyPosition) {
                hold?.cancel()
                press()
                scope.launch { glows[at]?.snapTo(1f) }
            }

            override fun lifted(at: KeyPosition) {
                scope.launch { glows[at]?.animateTo(0f, tween(GLOW_FADE_MS, easing = GlowSteps)) }
            }

            override fun type(key: Key) = type(key)

            override fun mayHold(finger: Long) {
                hold = scope.launch {
                    delay(HOLD_MS)
                    made.held(finger)
                }
            }

            override fun slideStarted(): Boolean {
                sliding = arrows.step != null
                return sliding
            }

            override fun slide(step: Int) {
                arrows.step?.invoke(step)
            }

            override fun slideEnded() {
                sliding = false
            }

            override fun backspaceHeld(held: Boolean) {
                this.held?.cancel()
                this.held = if (held) scope.launch { repeatDeletes { repeat(it) } } else null
            }
        })
        made
    }
    Column(modifier.fillMaxWidth().pointerInput(touches) { follow(touches) }) {
        for ((rowIndex, row) in rows.withIndex()) {
            Row(Modifier.fillMaxWidth()) {
                for ((column, key) in row.withIndex()) {
                    val glow = remember(rowIndex, column) { glows.getOrPut(KeyPosition(rowIndex, column)) { Animatable(0f) } }
                    val shift = key.action == KeyAction.SHIFT
                    if (key.lead > 0f) Spacer(Modifier.weight(key.lead))
                    KeyboardKey(
                        key,
                        look = KeyLook(
                            symbols = layout.page == Page.SYMBOLS,
                            enter = layout.field.enter,
                            shifted = shift && (layout.shifted || layout.capsLock),
                            capsLock = shift && layout.capsLock,
                        ),
                        glow,
                        rail = if (key.label == " " && cursor.step != null) ({ sliding }) else null,
                        holdHint = key.hint?.let { mark ->
                            {
                                press()
                                type(Key(mark))
                            }
                        },
                        // The screen reader's way in.
                        click = {
                            press()
                            type(key)
                        },
                        large = layout.tablet,
                        Modifier.weight(key.weight - key.lead).padding(Tokens.KeyInset).height(height),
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
        touches.slideScale = (SLIDE_WIDTH.toPx() / size.width).coerceAtMost(1f)
        for (change in awaitPointerEvent().changes) {
            val finger = change.id.value
            val x = change.position.x / size.width
            val y = change.position.y / size.height
            when {
                change.pressed && change.previousPressed -> touches.move(finger, x)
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
    /** Set on a space bar that can be slid, and says whether it is being. */
    rail: (() -> Boolean)?,
    holdHint: (() -> Unit)?,
    click: () -> Unit,
    /** Set on a tablet, where the keys are bigger and what is written on them can be too. */
    large: Boolean,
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
    val holdLabel = key.hint?.let { stringResource(R.string.type_mark, it) }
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
                if (holdHint != null) {
                    onLongClick(holdLabel) {
                        holdHint()
                        true
                    }
                }
            }
            .clip(RoundedCornerShape(Tokens.SmallRadius))
            .background(if (look.shifted) Tokens.BrandGreen else Tokens.Panel)
            // Read only while drawing, so a tap repaints its own key and recomposes nothing.
            .drawBehind {
                glow(glow.value)
                icon?.invoke(this)
                if (rail != null) rail(rail())
            },
        contentAlignment = Alignment.Center,
    ) {
        if (icon == null && key.label != " ") {
            val size = when {
                key.label.length > 1 -> 17.sp
                key.label in SMALL_MARKS -> 26.sp
                large -> 24.sp
                else -> 22.sp
            }
            BasicText(key.label, maxLines = 1, softWrap = false, style = TextStyle(color = ink, fontSize = size))
        }
        key.hint?.let {
            // A fixed size: with large text it would run into the letter, which does grow.
            val small = with(LocalDensity.current) { 11.dp.toSp() }
            BasicText(
                it,
                Modifier.align(Alignment.TopEnd).padding(end = 5.dp, top = 2.dp).clearAndSetSemantics {},
                style = TextStyle(color = ink.copy(alpha = QUIET), fontSize = small),
            )
        }
    }
}

private fun DrawScope.glow(strength: Float) {
    if (strength <= 0f) return
    drawRect(Tokens.BrandGreen, alpha = GLOW_FILL * strength)
    // Half of the stroke falls outside the clip, so this shows as a 2 dp edge.
    drawRoundRect(Tokens.BrandGreen, alpha = strength, cornerRadius = CornerRadius(Tokens.SmallRadius.toPx()), style = Stroke(width = 4.dp.toPx()))
}

/** A thin line on the space bar that says it can be slid, lit while it is. */
private fun DrawScope.rail(lit: Boolean) {
    val y = size.height / 2
    val half = size.width * if (lit) 0.4f else 0.16f
    drawLine(
        if (lit) Tokens.BrandGreen else Tokens.Muted.copy(alpha = QUIET),
        Offset(size.width / 2 - half, y),
        Offset(size.width / 2 + half, y),
        strokeWidth = 2.dp.toPx(),
        cap = StrokeCap.Round,
    )
}

/** A hairline of light along the top edge, brightest in the middle. */
private fun DrawScope.horizon() {
    drawRect(Brush.horizontalGradient(listOf(Color.Transparent, Tokens.BrandGreen.copy(alpha = 0.55f), Color.Transparent)), size = Size(size.width, 1.dp.toPx()))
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

/** How strongly the marks that are only hints are drawn. */
private const val QUIET = 0.5f
private const val SMALL_MARKS = ".,'"
private const val MOST_OF_SCREEN = 0.55f
private const val MAX_KEY_TEXT_SCALE = 1.3f
private val SMALLEST_WORD = 13.dp
private const val GLOW_FILL = 0.4f
private const val GLOW_FADE_MS = 200
private const val GLOW_STEPS = 4
/** Long enough that a slow thumb still types its letter. */
private const val HOLD_MS = 350L
/** The widest the keys are before a slide along the space bar stops growing with them. */
private val SLIDE_WIDTH = 420.dp

/**
 * The glow goes out in a few steps and not on every frame. A value that has not changed repaints nothing, so a
 * key is painted four times as it fades instead of a dozen or more.
 */
private val GlowSteps = Easing { floor(it * GLOW_STEPS) / GLOW_STEPS }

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

/** Sliding along the space bar. [step] moves the cursor by one, and is null where that cannot be done. */
internal class CursorSlide(val step: ((Int) -> Unit)?) {
    companion object {
        val None = CursorSlide(null)
    }
}

/** The mic button. [shown] is false in password fields. [setup] opens what a problem line offers to fix. */
internal class MicKey(val shown: Boolean, val state: VoiceState, val tap: () -> Unit, val setup: () -> Unit = {}) {
    companion object {
        val None = MicKey(false, VoiceState.Off, {})
    }
}

/** The row above the keys: the clipboard button, then suggestions or the last copy, then the mic. */
@Composable
private fun TopRow(strip: () -> Strip, onPick: (Candidate) -> Unit, panel: ClipPanel, mic: MicKey, height: Dp, onPress: () -> Unit) {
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
        // Each letter changes the words, but seldom which of these shows, and only that is read here.
        val current by rememberUpdatedState(strip)
        val words = Modifier.widthIn(max = Tokens.ReadingWidth).fillMaxWidth()
        val suggesting by remember { derivedStateOf { current().visible } }
        val idle by remember { derivedStateOf { current().candidates.all { it.next } } }
        Box(Modifier.weight(1f), contentAlignment = Alignment.Center) {
            when {
                voice != VoiceState.Off -> VoiceLine(voice, mic.setup, words.height(height))
                panel.clips != null -> Unit
                offered != null && idle -> {
                    val shown = stringResource(R.string.paste_clip, onOneLine(offered.text, 60))
                    Box(
                        words.padding(half).height(height)
                            .clip(RoundedCornerShape(Tokens.SmallRadius)).background(Tokens.Panel)
                            .clickable(role = Role.Button) {
                                onPress()
                                panel.actions.paste(offered)
                            }
                            .padding(horizontal = Tokens.Gap),
                        contentAlignment = Alignment.Center,
                    ) {
                        BasicText(shown, maxLines = 1, overflow = TextOverflow.Ellipsis, autoSize = shrinkToFit(16.sp), style = TextStyle(color = Tokens.BrandGreen))
                    }
                }
                suggesting -> SuggestionStrip(
                    current,
                    remember(onPress, onPick) {
                        { picked: Candidate ->
                            onPress()
                            onPick(picked)
                        }
                    },
                    height,
                    words,
                )
                else -> Unit
            }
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

/** The words above the keys at [largest] where they fit, and smaller, down to a size still read, where they do not. */
@Composable
private fun shrinkToFit(largest: TextUnit): TextAutoSize {
    val density = LocalDensity.current
    return remember(density, largest) {
        // The floor is a size on the glass: with large system text it must not grow until nothing fits.
        with(density) { TextAutoSize.StepBased(minFontSize = minOf(SMALLEST_WORD.toSp().value, largest.value).sp, maxFontSize = largest) }
    }
}

@Composable
private fun VoiceLine(state: VoiceState, onSetup: () -> Unit, modifier: Modifier) {
    val text = when (state) {
        VoiceState.Off -> return
        VoiceState.Starting -> R.string.voice_starting
        VoiceState.Listening -> R.string.voice_listening
        is VoiceState.Problem -> state.message
    }
    val fixes = state is VoiceState.Problem && state.setup
    val tap = if (fixes) Modifier.clip(RoundedCornerShape(Tokens.SmallRadius)).background(Tokens.Panel).clickable(role = Role.Button, onClick = onSetup) else Modifier
    // Read out as it changes: someone who cannot see the line needs to know when to speak.
    Box(modifier.then(tap).padding(horizontal = Tokens.Gap).semantics { liveRegion = LiveRegionMode.Polite }, contentAlignment = Alignment.Center) {
        BasicText(
            stringResource(text),
            maxLines = 2,
            autoSize = shrinkToFit(14.sp),
            style = TextStyle(color = if (state is VoiceState.Problem && !fixes) Tokens.Muted else Tokens.BrandGreen, textAlign = TextAlign.Center),
        )
    }
}

@Composable
private fun SuggestionStrip(words: () -> Strip, onPick: (Candidate) -> Unit, height: Dp, modifier: Modifier) {
    val strip = words()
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
                        // The start and the end both show, which tells long words apart where the start alone does not.
                        overflow = TextOverflow.MiddleEllipsis,
                        modifier = Modifier.padding(horizontal = half * 2),
                        autoSize = shrinkToFit(18.sp),
                        style = TextStyle(color = color),
                    )
                }
            }
        }
    }
}
