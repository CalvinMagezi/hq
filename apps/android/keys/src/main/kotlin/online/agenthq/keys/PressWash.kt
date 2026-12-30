package online.agenthq.keys

import androidx.compose.foundation.IndicationNodeFactory
import androidx.compose.foundation.interaction.FocusInteraction
import androidx.compose.foundation.interaction.InteractionSource
import androidx.compose.foundation.interaction.PressInteraction
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.drawscope.ContentDrawScope
import androidx.compose.ui.node.DelegatableNode
import androidx.compose.ui.node.DrawModifierNode
import androidx.compose.ui.node.invalidateDraw
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * The mark under a finger on anything that is not a letter key. Compose's own default is a dark tint meant
 * for debugging, which cannot be seen on these near-black surfaces, so a tap looked ignored. It stays a
 * moment after the finger lifts, or a quick tap would never be drawn.
 */
internal object PressWash : IndicationNodeFactory {
    override fun create(interactionSource: InteractionSource): DelegatableNode = Wash(interactionSource)

    override fun equals(other: Any?) = other === this

    override fun hashCode() = System.identityHashCode(this)
}

private class Wash(private val source: InteractionSource) : Modifier.Node(), DrawModifierNode {
    private var pressed = false
    private var focused = false
    private var linger: Job? = null

    override fun onAttach() {
        coroutineScope.launch {
            source.interactions.collect { interaction ->
                when (interaction) {
                    is PressInteraction.Press -> {
                        linger?.cancel()
                        pressed = true
                    }
                    is PressInteraction.Release -> linger = launch {
                        delay(LINGER_MS)
                        pressed = false
                        invalidateDraw()
                    }
                    // The touch turned into a scroll: nothing was pressed.
                    is PressInteraction.Cancel -> pressed = false
                    is FocusInteraction.Focus -> focused = true
                    is FocusInteraction.Unfocus -> focused = false
                }
                invalidateDraw()
            }
        }
    }

    override fun ContentDrawScope.draw() {
        drawContent()
        val strength = if (pressed) PRESSED else if (focused) FOCUSED else return
        drawRect(Tokens.Ink, alpha = strength)
    }
}

private const val PRESSED = 0.14f
private const val FOCUSED = 0.1f
private const val LINGER_MS = 90L
