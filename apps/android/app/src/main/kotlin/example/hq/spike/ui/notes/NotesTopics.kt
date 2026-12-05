package example.hq.spike.ui.notes

import android.app.Application
import example.hq.spike.R
import example.hq.spike.data.HqClient
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.TopicActionResult
import example.hq.spike.data.TopicRef
import example.hq.spike.data.addTopicNote
import example.hq.spike.data.bindTopicFolder
import example.hq.spike.data.createTopic
import example.hq.spike.data.listTopics
import example.hq.spike.data.removeTopicNote
import example.hq.spike.data.topicDetail
import example.hq.spike.data.topicNotes
import example.hq.spike.data.undoTopicEvent
import example.hq.spike.data.unbindTopicFolder
import example.hq.spike.ui.chat.Notice
import example.hq.spike.ui.chat.TopicActions
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/** The rules of the topic pages in the Vault that need no screen. */
object AreaRules {
    const val ROW_MAX = 8
    const val PICK_MAX = 30
    private const val NAME_MAX = 80

    /** HQ refuses a topic name of no letters or of more than 80. */
    fun nameOk(name: String): Boolean = name.trim().let { it.isNotEmpty() && it.length <= NAME_MAX }

    /** A page of notes added to what was read, each path once, the newest first as HQ sent them. */
    fun append(held: List<example.hq.spike.data.TopicNote>, page: List<example.hq.spike.data.TopicNote>): List<example.hq.spike.data.TopicNote> {
        val seen = held.mapTo(HashSet()) { it.path }
        return held + page.filter { seen.add(it.path) }
    }

    /** A 404 or a 409 on the topic routes means this HQ has no topics, or has them off: the home draws no row and the pages no chips. */
    fun noTopics(status: Int): Boolean = status == HqClient.HTTP_NOT_FOUND || status == HqClient.HTTP_CONFLICT
}

/**
 * The Vault's side of Topics: the row on the home, a topic's page, and putting a note or a folder in a topic. Everything here asks HQ and keeps the answer in
 * [state]; a failed read leaves what was shown, and a refused change says why in the line at the foot.
 */
internal class NotesTopics(
    private val app: Application,
    private val client: HqClient,
    private val state: MutableStateFlow<NotesUi>,
    private val scope: CoroutineScope,
    private val push: (NotesRoute) -> Unit,
    /** Reads the page on top again after a change, and the home row. */
    private val reload: () -> Unit,
) {
    /** The open topics on the home. An answer that says there are none (or that this HQ has no topics) clears the row; a failed read keeps it. */
    fun loadRow() {
        scope.launch {
            val row: List<TopicRef>? = try {
                client.listTopics("open", null, AreaRules.ROW_MAX).map { it.ref }
            } catch (e: HqUnavailable) {
                if (AreaRules.noTopics(e.status)) emptyList() else null
            }
            if (row != null) state.update { it.copy(topicRow = row) }
        }
    }

    fun open(ref: TopicRef) {
        if ((state.value.top as? NotesRoute.Topic)?.ref?.id == ref.id) return
        push(NotesRoute.Topic(ref))
        loadArea(ref)
    }

    /** Reads the topic's page and its first notes. [quiet] keeps what is drawn while it reads again (after a change). */
    fun loadArea(ref: TopicRef, quiet: Boolean = false) {
        if (!quiet) state.update { it.copy(area = AreaView(ref)) }
        scope.launch {
            val detail = try {
                client.topicDetail(ref.id)
            } catch (e: HqUnavailable) {
                val gone = e.status == HqClient.HTTP_NOT_FOUND || AreaRules.noTopics(e.status)
                state.update { s ->
                    val a = s.area
                    // A quiet read that failed leaves the page as it was.
                    if (a == null || a.ref.id != ref.id || (quiet && a.phase == AreaPhase.Ready)) s else s.copy(area = a.copy(phase = if (gone) AreaPhase.Gone else AreaPhase.Failed))
                }
                return@launch
            }
            state.update { s ->
                val a = s.area
                if (a == null || a.ref.id != ref.id) s
                else if (detail == null) s.copy(area = a.copy(phase = AreaPhase.Gone))
                else s.copy(area = a.copy(ref = detail.topic.ref, phase = AreaPhase.Ready, detail = detail, notes = detail.notes?.items.orEmpty(), total = detail.notes?.total ?: 0, partial = detail.notes?.partial ?: false, paging = false))
            }
        }
    }

    fun retry() { (state.value.area?.ref)?.let { loadArea(it) } }

    /** The next page of notes, when the topic holds more than has been read. */
    fun more() {
        val a = state.value.area ?: return
        if (a.paging || a.phase != AreaPhase.Ready || a.notes.size >= a.total) return
        state.update { s -> s.copy(area = s.area?.copy(paging = true)) }
        scope.launch {
            val page = try { client.topicNotes(a.ref.id, offset = a.notes.size) } catch (e: HqUnavailable) { null }
            state.update { s ->
                val now = s.area
                if (now == null || now.ref.id != a.ref.id) s
                else if (page == null) s.copy(area = now.copy(paging = false))
                else s.copy(area = now.copy(paging = false, notes = AreaRules.append(now.notes, page.items), total = page.total, partial = page.partial))
            }
        }
    }

    fun removeNote(path: String) = change { id -> client.removeTopicNote(id, path) }

    fun unbindFolder(path: String) = change { id -> client.unbindTopicFolder(id, path) }

    private fun change(call: suspend (String) -> TopicActionResult) {
        val a = state.value.area ?: return
        scope.launch {
            try {
                done(call(a.ref.id))
                loadArea(a.ref, quiet = true)
            } catch (e: HqUnavailable) {
                say(e)
            }
        }
    }

    /** Opens the sheet for a note or a folder, and reads the topics to choose from. */
    fun pick(path: String, folder: Boolean) {
        state.update { it.copy(topicPick = TopicPick(path, folder)) }
        scope.launch {
            val topics = try { client.listTopics("open", null, AreaRules.PICK_MAX) } catch (e: HqUnavailable) { null }
            state.update { s ->
                val p = s.topicPick
                if (p == null || p.path != path) s else s.copy(topicPick = p.copy(topics = topics, failed = topics == null))
            }
        }
    }

    fun closePick() = state.update { it.copy(topicPick = null) }

    /** The note or folder goes into the topic [id]. */
    fun choose(id: String) {
        val p = state.value.topicPick ?: return
        if (p.busy) return
        state.update { s -> s.copy(topicPick = s.topicPick?.copy(busy = true)) }
        scope.launch {
            try {
                done(if (p.folder) client.bindTopicFolder(id, p.path) else client.addTopicNote(id, p.path))
                state.update { it.copy(topicPick = null) }
                reload()
            } catch (e: HqUnavailable) {
                state.update { s -> s.copy(topicPick = s.topicPick?.copy(busy = false)) }
                say(e)
            }
        }
    }

    /** A new, empty topic with the name typed, and the note or folder in it at once. */
    fun create(name: String) {
        val p = state.value.topicPick ?: return
        if (p.busy || !AreaRules.nameOk(name)) return
        state.update { s -> s.copy(topicPick = s.topicPick?.copy(busy = true)) }
        scope.launch {
            try {
                val made = client.createTopic(name.trim()).topics.firstOrNull()
                if (made == null) {
                    state.update { s -> s.copy(topicPick = s.topicPick?.copy(busy = false), notice = Notice(app.getString(R.string.vault_topic_create_failed))) }
                    return@launch
                }
                state.update { s -> s.copy(topicPick = s.topicPick?.copy(busy = false)) }
                choose(made.id)
            } catch (e: HqUnavailable) {
                state.update { s -> s.copy(topicPick = s.topicPick?.copy(busy = false)) }
                say(e)
            }
        }
    }

    /** Takes back the change the Undo snackbar offered. */
    suspend fun undo(event: Long) {
        try {
            client.undoTopicEvent(event)
            reload()
        } catch (e: HqUnavailable) {
            say(e)
        }
    }

    /** What an action answered: the line under the page offers Undo for it, when HQ gave an event to undo. */
    private fun done(r: TopicActionResult) {
        r.undoEvent?.let { ev -> state.update { s -> VaultReducer.pend(s, PendingUndo.TopicChange(ev)) } }
    }

    private fun say(e: HqUnavailable) = state.update { it.copy(notice = Notice(app.getString(TopicActions.errorWords(e)))) }
}
