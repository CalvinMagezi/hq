package example.hq.spike.ui.notes

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollSource

/**
 * Whether the foot of a note page (the previous/next row and the Ask HQ dock) is on screen while the note is being read.
 *
 * Reading down hides it so the whole screen between the title bar and the navigation bar is text; one short pull back up
 * brings it back. A run of movement in one direction has to pass [threshold] pixels before anything changes, so a small
 * wobble of the thumb does not flash the dock. The page forces it on at the top of the note and while a question is being
 * written or answered, so nothing here can hide a draft.
 */
internal class ReadingChrome(private val threshold: Float = 48f) {
    var shown by mutableStateOf(true)
        private set
    private var run = 0f

    /** [dy] is how far the list actually moved: negative when the text moves up, which is the reader going down the note. */
    fun onMoved(dy: Float) {
        if (dy == 0f) return
        if ((dy > 0f) != (run > 0f)) run = 0f
        run += dy
        if (run <= -threshold) shown = false else if (run >= threshold) shown = true
    }

    fun show() { shown = true; run = 0f }

    /** Listens to the note list without taking any of its scroll; only what the list really moved counts, so the overscroll at either end does nothing. */
    val connection = object : NestedScrollConnection {
        override fun onPostScroll(consumed: Offset, available: Offset, source: NestedScrollSource): Offset {
            onMoved(consumed.y)
            return Offset.Zero
        }
    }
}
