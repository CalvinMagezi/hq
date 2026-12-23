package online.agenthq.keys

import android.view.inputmethod.InputConnection

/**
 * The text before the cursor, as far as the keyboard needs it. Asking the app for it is a round trip that waits
 * for the app's own main thread, and a busy app can take longer over it than the key press itself. So what the
 * keyboard types is added to what it last read, and the app is asked again only once the cursor is somewhere the
 * keyboard did not put it.
 */
internal class TextBox(private val connection: () -> InputConnection?) {
    private var known: String? = null
    /** There is more text before [known] than was read. */
    private var cut = false
    private var insideWord = false
    /** Where the cursor will be once the app has caught up, or [UNKNOWN]. */
    private var cursor = UNKNOWN
    private var selecting = false

    fun open(selectionStart: Int, selectionEnd: Int) {
        forget()
        selecting = selectionStart != selectionEnd
        cursor = minOf(selectionStart, selectionEnd).coerceAtLeast(UNKNOWN)
    }

    /** The app may have changed the text in a way the keyboard cannot follow. */
    fun forget() {
        known = null
        insideWord = false
        cursor = UNKNOWN
    }

    /** Up to [READ] characters before the cursor. Empty when the app does not answer. */
    fun before(): String {
        known?.takeIf { !cut || it.length >= LOOKBACK }?.let { return it }
        val now = connection() ?: return ""
        val read = now.getTextBeforeCursor(READ, 0)?.toString() ?: return ""
        insideWord = now.getTextAfterCursor(1, 0)?.firstOrNull()?.isLetterOrDigit() == true
        cut = read.length >= READ
        known = read
        return read
    }

    /** True when the word before the cursor stops there: nothing is selected and no letter follows. */
    fun atWordEnd(): Boolean {
        before()
        return !selecting && !insideWord
    }

    fun type(text: String): Boolean {
        if (connection()?.commitText(text, 1) != true) return false
        wrote(0, text)
        return true
    }

    /**
     * Puts [with] in place of [old], which must be what stands before the cursor. The app is asked first, since
     * deleting by count from a text that has changed would eat the wrong letters.
     */
    fun replace(old: String, with: String): Boolean {
        val now = connection() ?: return false
        if (selecting || now.getTextBeforeCursor(old.length, 0)?.toString() != old) {
            forget()
            return false
        }
        now.beginBatchEdit()
        now.deleteSurroundingText(old.length, 0)
        if (with.isNotEmpty()) now.commitText(with, 1)
        now.endBatchEdit()
        wrote(old.length, with)
        return true
    }

    /**
     * Deletes the character before the cursor. False when that is better left to a backspace key event: with
     * something selected, at the start of the box, or where one sign is made of several characters.
     */
    fun deleteOne(): Boolean {
        val last = before().lastOrNull() ?: return false
        if (selecting || !(last in ' '..'~' || last == '\n')) return false
        return delete(1)
    }

    fun delete(count: Int): Boolean {
        if (selecting || connection()?.deleteSurroundingText(count, 0) != true) return false
        wrote(count, "")
        return true
    }

    private fun wrote(removed: Int, added: String) {
        known = known?.let { it.dropLast(removed) + added }
        if (cursor != UNKNOWN) cursor += added.length - removed
        selecting = false
        val length = known?.length ?: return
        if (length > KEEP) {
            known = known?.takeLast(READ)
            cut = true
        }
    }

    /**
     * The app says the cursor went from [oldStart] to [start]..[end]. False when that is only the app catching up
     * with what was typed here, so there is nothing new to look at.
     */
    fun moved(oldStart: Int, start: Int, end: Int): Boolean {
        if (start == end && cursor != UNKNOWN && !selecting) {
            if (start == cursor) return false
            // Still on its way: several keys were typed before the app reported the first of them.
            val between = if (oldStart <= cursor) start in oldStart..cursor else start in cursor..oldStart
            if (oldStart != cursor && between) return false
        }
        forget()
        selecting = start != end
        cursor = start
        return true
    }

    private companion object {
        const val UNKNOWN = -1
        const val READ = 256
        const val KEEP = 2 * READ
    }
}
