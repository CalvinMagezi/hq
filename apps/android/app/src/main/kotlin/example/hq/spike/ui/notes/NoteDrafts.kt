package example.hq.spike.ui.notes

import android.content.SharedPreferences
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue

/**
 * The words of an editor that was never saved, kept on the phone so a stopped app does not lose them. One draft for each note, and
 * one for each folder a new note was started in. [Kept.base] is the note's hash when the editor opened: a draft that comes back
 * after the note changed elsewhere is then a conflict the owner decides, not a silent overwrite.
 */
internal class NoteDrafts(private val prefs: SharedPreferences) {
    data class Kept(val text: String, val title: String, val base: String?)

    /** Keeps what [w] holds now; an editor with nothing unsaved leaves no draft behind. */
    fun keep(w: WriteState) {
        if (!w.dirty) return forget(w)
        val key = key(w.path, w.openedIn)
        prefs.edit().putString(key, w.text.text).putString(TITLE + key, if (w.isNew) w.title else null).putString(BASE + key, w.base).apply()
    }

    fun find(path: String?, folder: String = ""): Kept? {
        val key = key(path, folder)
        return prefs.getString(key, null)?.let { Kept(it, prefs.getString(TITLE + key, null).orEmpty(), prefs.getString(BASE + key, null)) }
    }

    fun forget(w: WriteState) {
        val key = key(w.path, w.openedIn)
        prefs.edit().remove(key).remove(TITLE + key).remove(BASE + key).apply()
    }

    private fun key(path: String?, folder: String) = path ?: "new:$folder"

    companion object {
        private const val TITLE = "title:"
        private const val BASE = "base:"

        /** The editor for a note that is open: its own words, or the [kept] draft over them. */
        fun editor(path: String, folder: String, title: String, body: String, hash: String?, kept: Kept?, caret: (String) -> Int = String::length): WriteState {
            val text = kept?.text ?: body
            val w = WriteState(path, folder, title, TextFieldValue(text, TextRange(caret(text))), original = body, base = hash)
            if (kept == null || text == body) return w
            // A draft from before the base was kept has none: it saves over the note as it is now, as it always did.
            val base = kept.base ?: hash
            return w.copy(status = SaveStatus.Unsaved, base = base, conflict = if (base != hash) Conflict(null) else null)
        }

        /** The editor for a new note in [folder], with what was typed there last time and never saved. */
        fun blank(folder: String, kept: Kept?): WriteState {
            val text = kept?.text.orEmpty()
            val w = WriteState(null, folder, kept?.title.orEmpty(), TextFieldValue(text, TextRange(text.length)), original = "")
            return if (w.dirty) w.copy(status = SaveStatus.Unsaved) else w
        }

        /** What typing does to the editor. While a Save is on its way the words stand still, so nothing typed after it can be lost when the page closes. */
        fun typed(w: WriteState, text: TextFieldValue): WriteState = when {
            w.status == SaveStatus.Saving -> if (text.text == w.text.text) w.copy(text = text) else w
            else -> w.copy(text = text, status = if (text.text != w.original) SaveStatus.Unsaved else w.status)
        }

        fun titled(w: WriteState, title: String): WriteState = if (w.status == SaveStatus.Saving) w else w.copy(title = title, status = SaveStatus.Unsaved)
    }
}
