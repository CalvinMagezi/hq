package example.hq.spike.ui.notes

import android.app.Application
import example.hq.spike.R
import example.hq.spike.data.HqClient
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.NoteVersion
import example.hq.spike.data.noteBefore
import example.hq.spike.data.noteVersions
import example.hq.spike.data.putBackNote
import example.hq.spike.ui.chat.Notice
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/** What the About this note sheet shows. */
data class AboutView(
    val path: String,
    /** Newest first; null while HQ is being asked. */
    val versions: List<NoteVersion>? = null,
    val failed: Boolean = false,
    /** The text HQ's last change replaced, when that change is still the note and HQ kept it. */
    val before: String? = null,
    val busy: Boolean = false,
    /** The string that says why the last Put it back did nothing. */
    val problem: Int? = null,
)

/** The rules of the sheet that need no screen. The words match the web's About this note. */
object AboutRules {
    /** Only a change HQ or a helper made can be put back, and only while it is still the note. */
    fun changeToPutBack(versions: List<NoteVersion>): NoteVersion? = versions.firstOrNull { it.isCurrent && it.sourceKind == "agent" }

    /** Who wrote a version: the string, and the helper's name when the string takes one. */
    fun who(v: NoteVersion): Pair<Int, String?> = when {
        v.unattributed -> R.string.note_who_unknown to null
        v.sourceKind == "human" -> R.string.note_who_you to null
        v.sourceKind == "generated" || v.sourceKind == "system" -> R.string.note_who_hq to null
        v.sourceKind == "imported" -> R.string.note_who_imported to null
        v.sourceKind != "agent" || v.actor.isNullOrBlank() -> R.string.note_who_unknown to null
        // HQ's own chat writes as the agent named "hq"; only another name is a helper.
        v.actor.trim().equals("hq", ignoreCase = true) -> R.string.note_who_hq to null
        else -> R.string.note_who_helper to v.actor
    }

    fun review(v: NoteVersion): Int = when {
        v.unattributed -> R.string.note_review_unknown
        v.reviewState == "accepted" -> R.string.note_review_accepted
        v.reviewState == "reviewed" -> R.string.note_review_reviewed
        v.reviewState == "disputed" -> R.string.note_review_disputed
        v.reviewState == "superseded" -> R.string.note_review_superseded
        else -> R.string.note_review_unreviewed
    }

    /** Now for the newest, First for the oldest, Before between. */
    fun place(index: Int, total: Int): Int = when {
        index == 0 -> R.string.note_history_now
        index == total - 1 -> R.string.note_history_first
        else -> R.string.note_history_before
    }
}

/** The Vault's side of About this note: reading who wrote it, and putting back what HQ replaced. */
internal class NotesAbout(
    private val app: Application,
    private val client: HqClient,
    private val state: MutableStateFlow<NotesUi>,
    private val scope: CoroutineScope,
    /** The note at this path now holds the earlier text: read it again and drop its Changed mark. */
    private val putBackDone: (String) -> Unit,
) {
    fun open() {
        val path = (state.value.reader as? ReaderPhase.Ready)?.note?.path ?: return
        state.update { it.copy(menu = false, about = AboutView(path)) }
        read(path)
    }

    fun close() = state.update { it.copy(about = null) }

    fun retry() {
        val path = state.value.about?.path ?: return
        state.update { it.copy(about = AboutView(path)) }
        read(path)
    }

    fun putBack() {
        val about = state.value.about ?: return
        val change = about.versions?.let(AboutRules::changeToPutBack) ?: return
        if (about.busy) return
        set(about.path) { it.copy(busy = true, problem = null) }
        scope.launch {
            val done = try {
                client.putBackNote(about.path, change.id)
            } catch (e: HqUnavailable) {
                set(about.path) { it.copy(busy = false, problem = R.string.note_put_back_failed) }
                return@launch
            }
            if (done) {
                state.update { it.copy(about = null, notice = Notice(app.getString(R.string.note_put_back_done))) }
                putBackDone(about.path)
            } else {
                // A newer edit is there: show it, with the reason nothing was written over it.
                set(about.path) { AboutView(about.path, problem = R.string.note_put_back_stale) }
                read(about.path)
            }
        }
    }

    private fun read(path: String) {
        scope.launch {
            try {
                val versions = client.noteVersions(path)
                val before = AboutRules.changeToPutBack(versions)?.let { client.noteBefore(path, it.id) }
                set(path) { it.copy(versions = versions, before = before, failed = false, busy = false) }
            } catch (e: HqUnavailable) {
                set(path) { it.copy(failed = true, busy = false) }
            }
        }
    }

    /** An answer for a note whose sheet was closed, or left for another, is dropped. */
    private fun set(path: String, change: (AboutView) -> AboutView) =
        state.update { s -> if (s.about?.path == path) s.copy(about = change(s.about)) else s }
}
