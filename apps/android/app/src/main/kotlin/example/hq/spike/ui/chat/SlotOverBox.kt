package example.hq.spike.ui.chat

import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.tween
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import example.hq.spike.ui.theme.Motion

/**
 * What the chat asks of the owner ([slot]) over the message box ([box]). The box is measured first and always keeps its place, the
 * conversation keeps a strip above, and the slot gets what is left between them and scrolls when it needs more: an approval with a long
 * command, or two of them at once, used to push the box and its own buttons off the screen. [key] is what the slot holds: a new thing
 * starts at its top.
 */
@Composable
internal fun SlotOverBox(key: Any?, slot: @Composable ColumnScope.() -> Unit, box: @Composable () -> Unit) {
    val scroll = rememberScrollState()
    LaunchedEffect(key) { scroll.scrollTo(0) }
    Layout(
        content = {
            // The slot grows and shrinks over a moment: typing the first letter puts "what needs you now" away, and the chat above must not hop for it.
            Column(Modifier.animateContentSize(tween(Motion.FAST_MS, easing = Motion.Enter)).verticalScroll(scroll), content = slot)
            Column { box() }
        },
    ) { (slotM, boxM), c ->
        val wide = Constraints(minWidth = c.maxWidth, maxWidth = c.maxWidth, maxHeight = c.maxHeight)
        val under = boxM.measure(wide)
        val room = if (c.hasBoundedHeight) SlotRoom.of(c.maxHeight, under.height, PEEK.roundToPx()) else Constraints.Infinity
        val over = slotM.measure(wide.copy(maxHeight = room))
        layout(c.maxWidth, over.height + under.height) {
            over.place(0, 0)
            under.place(0, over.height)
        }
    }
}

/** How tall the slot may be, in one unit throughout. */
internal object SlotRoom {
    /** What [space] leaves once the box and a strip of the conversation have theirs. With very little space (the keyboard is up) the strip gives way, and the slot has at least half. */
    fun of(space: Int, box: Int, peek: Int): Int {
        val left = (space - box).coerceAtLeast(0)
        return maxOf(left - peek, left / 2)
    }
}

/** The strip of the conversation that stays in sight above the slot. */
private val PEEK = 40.dp
