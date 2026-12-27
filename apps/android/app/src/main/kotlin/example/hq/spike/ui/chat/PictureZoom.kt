package example.hq.spike.ui.chat

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size

/** How far a picture is zoomed: [scale] times the size that fits the screen, and [move] pixels away from the middle. */
data class Zoom(val scale: Float = 1f, val move: Offset = Offset.Zero) {
    /**
     * A pinch or drag: the picture grows by [factor] about [at] (measured from the middle of the screen) and follows the fingers
     * by [pan]. [view] is the screen and [fitted] the picture as it fits it, both in pixels.
     */
    fun gesture(at: Offset, pan: Offset, factor: Float, most: Float, fitted: Size, view: Size): Zoom {
        val next = (scale * factor).coerceIn(1f, most)
        val moved = at + pan - (at - move) * (next / scale)
        return Zoom(next, within(moved, next, fitted, view))
    }

    /** A double tap: back to the whole picture, or in to fill the screen (at least two and a half times) around [at]. */
    fun doubleTap(at: Offset, most: Float, fitted: Size, view: Size): Zoom {
        if (scale > 1.01f) return Zoom()
        val fill = maxOf(view.width / fitted.width, view.height / fitted.height)
        return gesture(at, Offset.Zero, maxOf(2.5f, fill), most, fitted, view)
    }

    companion object {
        /** The size [picture] takes when all of it is on a screen of [view]. */
        fun fit(picture: Size, view: Size): Size = picture * minOf(view.width / picture.width, view.height / picture.height)

        /** As far as twice the picture's own dots, and never less than four times the fitted size. */
        fun most(picture: Size, fitted: Size): Float = (2f * picture.width / fitted.width).coerceIn(4f, 16f)

        /** An edge of the picture never comes further in than the edge of the screen; a side smaller than the screen stays in the middle. */
        private fun within(move: Offset, scale: Float, fitted: Size, view: Size): Offset {
            val x = maxOf(0f, (fitted.width * scale - view.width) / 2f)
            val y = maxOf(0f, (fitted.height * scale - view.height) / 2f)
            return Offset(move.x.coerceIn(-x, x), move.y.coerceIn(-y, y))
        }
    }
}
