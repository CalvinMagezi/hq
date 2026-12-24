package online.agenthq.keys

import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Fill
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.unit.dp

// Drawn here rather than taken from the phone's font, where these signs come small, thin or not at all. Every
// icon is laid out on a square of 24 and drawn in the middle of its key.

private val Line = Stroke(width = 2f, cap = StrokeCap.Round, join = StrokeJoin.Round)

private fun DrawScope.icon(draw: DrawScope.() -> Unit) {
    val scale = 1.dp.toPx()
    withTransform({
        translate((size.width - 24 * scale) / 2, (size.height - 24 * scale) / 2)
        scale(scale, scale, Offset.Zero)
    }) { draw() }
}

private fun line(vararg points: Pair<Float, Float>, closed: Boolean = false) = Path().apply {
    points.forEachIndexed { i, (x, y) -> if (i == 0) moveTo(x, y) else lineTo(x, y) }
    if (closed) close()
}

private val ShiftArrow = line(12f to 3.5f, 20f to 12f, 15.5f to 12f, 15.5f to 18f, 8.5f to 18f, 8.5f to 12f, 4f to 12f, closed = true)
private val EraseTag = line(9f to 5.5f, 21.5f to 5.5f, 21.5f to 18.5f, 9f to 18.5f, 2.5f to 12f, closed = true)
private val EraseCross = Path().apply {
    addPath(line(12.5f to 9f, 18f to 15f))
    addPath(line(18f to 9f, 12.5f to 15f))
}
private val NewLine = Path().apply {
    addPath(line(20f to 5f, 20f to 13f, 4.5f to 13f))
    addPath(line(9f to 8.5f, 4.5f to 13f, 9f to 17.5f))
}
private val Arrow = Path().apply {
    addPath(line(4f to 12f, 20f to 12f))
    addPath(line(13.5f to 5.5f, 20f to 12f, 13.5f to 18.5f))
}
private val Tick = line(4.5f to 12.5f, 10f to 18f, 20f to 7f)
private val Plane = Path().apply {
    addPath(line(4f to 4f, 21f to 12f, 4f to 20f, 6.5f to 12f, closed = true))
    addPath(line(6.5f to 12f, 13f to 12f))
}

internal fun DrawScope.shiftIcon(color: Color, filled: Boolean, locked: Boolean) = icon {
    if (filled) drawPath(ShiftArrow, color, style = Fill)
    drawPath(ShiftArrow, color, style = Line)
    if (locked) drawLine(color, Offset(8.5f, 22f), Offset(15.5f, 22f), Line.width, StrokeCap.Round)
}

internal fun DrawScope.backspaceIcon(color: Color) = icon {
    drawPath(EraseTag, color, style = Line)
    drawPath(EraseCross, color, style = Line)
}

internal fun DrawScope.enterIcon(kind: EnterKey, color: Color) = icon {
    when (kind) {
        EnterKey.NEWLINE -> drawPath(NewLine, color, style = Line)
        EnterKey.GO, EnterKey.NEXT -> drawPath(Arrow, color, style = Line)
        EnterKey.SEND -> drawPath(Plane, color, style = Line)
        EnterKey.DONE -> drawPath(Tick, color, style = Line)
        EnterKey.SEARCH -> {
            drawCircle(color, 6f, Offset(10.5f, 10.5f), style = Line)
            drawLine(color, Offset(15f, 15f), Offset(20f, 20f), Line.width, StrokeCap.Round)
        }
    }
}

internal fun DrawScope.micIcon(color: Color) = icon {
    drawRoundRect(color, Offset(9f, 3f), Size(6f, 11f), CornerRadius(3f), style = Line)
    drawArc(color, 0f, 180f, useCenter = false, topLeft = Offset(5.5f, 5f), size = Size(13f, 13f), style = Line)
    drawPath(line(12f to 18f, 12f to 21f), color, style = Line)
}

internal fun DrawScope.clipboardIcon(color: Color) = icon {
    drawRoundRect(color, Offset(5f, 4.5f), Size(14f, 16.5f), CornerRadius(2f), style = Line)
    drawRoundRect(color, Offset(9f, 2.5f), Size(6f, 4f), CornerRadius(1f), style = Fill)
}
