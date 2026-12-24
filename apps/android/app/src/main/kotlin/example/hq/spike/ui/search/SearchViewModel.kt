package example.hq.spike.ui.search

import android.app.Application
import android.content.Context
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import example.hq.spike.R
import example.hq.spike.data.Connection
import example.hq.spike.data.HqClient.TaskItem
import example.hq.spike.data.MessageHit
import example.hq.spike.data.TopicHit
import example.hq.spike.data.searchMessages
import example.hq.spike.data.topicDetail
import example.hq.spike.data.topicNotes
import example.hq.spike.data.HqServices
import example.hq.spike.data.HqUnavailable
import example.hq.spike.ui.chat.ChatRow
import example.hq.spike.ui.chat.blocks.NoteRefs
import example.hq.spike.ui.helpers.HelperCard
import example.hq.spike.ui.notes.SearchHit
import example.hq.spike.ui.startup.StartRules
import kotlinx.coroutines.Job
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import example.hq.spike.data.searchNoteHits

/** Why the notes could not be searched, one per failure line of wave-4/02-search.md section 5. */
enum class NotesFail(val line: Int) {
    Starting(R.string.fail_search_notes_chats_starting),
    Restarting(R.string.fail_search_notes_chats_restarting),
    Stopped(R.string.fail_search_notes_chats_stopped),
    Timeout(R.string.fail_search_notes_chats_timeout),
    ;

    companion object {
        /** The line for the state HQ is in when the ask failed; any other state is a plain no-answer. */
        fun of(c: Connection): NotesFail = when (c) {
            is Connection.Starting -> Starting
            is Connection.Restarting -> Restarting
            is Connection.Stopped -> Stopped
            else -> Timeout
        }
    }
}

/** The topic a `#tag` in the field names: what it is, and how many notes and messages it holds. */
data class TagTopic(val ref: example.hq.spike.data.TopicRef, val notes: Int, val messages: Int)

data class SearchUi(
    val open: Boolean = false,
    val query: String = "",
    val scope: SearchScope = SearchScope.All,
    /** A notes folder (under Notebooks) the search stays in, asked of HQ, never filtered on the phone. */
    val folder: String? = null,
    /** Only notes HQ wrote, asked of HQ. */
    val writtenByHq: Boolean = false,
    /** Only notes with this front-matter tag (no leading #), asked of HQ. */
    val tag: String? = null,
    /** Tags the phone knows from the notes it has listed, offered as chips next to the active one. */
    val tags: List<String> = emptyList(),
    val notes: List<SearchHit> = emptyList(),
    val tasks: List<TaskItem> = emptyList(),
    val chats: List<ChatRow> = emptyList(),
    /** What was said, found in the text of messages (the main chat and earlier ones), asked of HQ. */
    val messages: List<MessageHit> = emptyList(),
    /** No message held every word typed, so the messages hold some of them. */
    val messagesPartial: Boolean = false,
    /** Topics found by what they hold or are called, while topics are on. */
    val topics: List<TopicHit> = emptyList(),
    /** Only messages filed in this topic (its tag, no #), asked of HQ. */
    val topicTag: String? = null,
    /** Topics are on, so the search says it covers them and offers their tags. */
    val topicsOn: Boolean = false,
    /** Set when the field holds `#tag` and a topic has that tag: the notes below are that topic's. */
    val tagTopic: TagTopic? = null,
    val helpers: List<HelperCard> = emptyList(),
    val loading: Boolean = false,
    /** Set when notes (and so chats) could not be searched; null otherwise, so "Nothing matches that" is never said for a failed ask. */
    val notesFail: NotesFail? = null,
    /** HQ is not answering, so chats are not searched and their chip has no number. */
    val hqDown: Boolean = false,
    /** Notes per folder, from the hits of a search with no folder; null once HQ returned a full page, as the count would lie. */
    val folders: Map<String, Int>? = null,
    val recent: List<String> = emptyList(),
    /** Recent searches were just cleared and Undo is offered. */
    val cleared: Boolean = false,
    /** When the copy of tasks and helpers shown while HQ is down was saved, in epoch milliseconds. */
    val savedAtMs: Long? = null,
    /** The helpers are on a server HQ, which the row says. */
    val server: Boolean = false,
) {
    val notesCapped: Boolean get() = notes.size >= SearchViewModel.NOTE_HITS
}

class SearchActions(
    val onOpen: (SearchSources, SearchStart) -> Unit = { _, _ -> },
    val onClose: () -> Unit = {},
    /** Hides the search to show a result, keeping it so Back can bring it back. */
    val onHide: () -> Unit = {},
    val onQuery: (String) -> Unit = {},
    val onScope: (SearchScope) -> Unit = {},
    val onFolder: (String?) -> Unit = {},
    val onWrittenByHq: (Boolean) -> Unit = {},
    val onTag: (String?) -> Unit = {},
    val onTopicTag: (String?) -> Unit = {},
    val onRecent: (String) -> Unit = {},
    val onPicked: (String) -> Unit = {},
    val onClearRecent: () -> Unit = {},
    val onUndoClear: () -> Unit = {},
    val onClearedShown: () -> Unit = {},
    val onScrolled: (Int, Int) -> Unit = { _, _ -> },
)

/** The lists the phone already has, matched here so tasks and helpers still search while HQ is down. */
data class SearchSources(val tasks: List<TaskItem> = emptyList(), val chats: List<ChatRow> = emptyList(), val helpers: List<HelperCard> = emptyList(), val server: Boolean = false, val tags: List<String> = emptyList(), val topicsOn: Boolean = false)

/** One field across notes, tasks, chats and helpers. Notes ask HQ (and so do chats' rows); tasks and helpers are matched here. */
class SearchViewModel(app: Application) : AndroidViewModel(app) {
    private val services = HqServices.get(app)
    private val client = services.client
    private val prefs = app.getSharedPreferences("search", Context.MODE_PRIVATE)
    private val _state = MutableStateFlow(SearchUi())
    val state: StateFlow<SearchUi> = _state
    private var sources = SearchSources()
    private var job: Job? = null
    private var cleared: List<String> = emptyList()

    /** The search as it was when a result was opened, so Back from that page can bring it back (rule 9). */
    private var parked: SearchUi? = null
    var scrollAt: Pair<Int, Int> = 0 to 0
        private set

    val actions = SearchActions(
        onOpen = ::open, onClose = ::close, onHide = { _state.update { it.copy(open = false) } }, onQuery = ::query, onScope = ::scope, onFolder = ::folder, onWrittenByHq = ::writtenByHq, onTag = ::tag, onTopicTag = ::topicTag, onRecent = ::query,
        onPicked = ::remember, onClearRecent = ::clearRecent, onUndoClear = ::undoClear,
        onClearedShown = { _state.update { it.copy(cleared = false) } },
        onScrolled = { i, o -> scrollAt = i to o },
    )

    init {
        // When HQ answers again, a search that could not read notes runs itself again.
        viewModelScope.launch {
            services.status.collect { c ->
                val down = down(c)
                val s = _state.value
                if (s.open && s.hqDown != down) {
                    _state.update { it.copy(hqDown = down) }
                    if (!down && s.query.isNotBlank()) query(s.query)
                }
            }
        }
    }

    private fun down(c: Connection) = c is Connection.Starting || c is Connection.Restarting || c is Connection.Stopped

    /** Opens the one search where a link, a pill or a magnifier asks to start; the lists to match come with it. */
    private fun open(from: SearchSources, start: SearchStart) {
        sources = from
        parked = null
        job?.cancel()
        scrollAt = 0 to 0
        _state.update { SearchUi(open = true, scope = start.scope, folder = start.folder, writtenByHq = start.writtenByHq, tag = start.tag, tags = SearchMatch.tagChips(from.tags, start.tag), recent = recent(), hqDown = down(services.status.value), server = from.server, topicsOn = from.topicsOn) }
        if (start.query.isNotBlank()) query(start.query)
    }

    /** Back from a result: the same query, scope, folder and list, once. Returns false when there is nothing to bring back. */
    fun resume(): Boolean {
        val back = parked ?: return false
        parked = null
        _state.value = back.copy(open = true, recent = recent())
        return true
    }

    val canResume: Boolean get() = parked != null

    private fun close() {
        job?.cancel()
        parked = null
        _state.update { SearchUi(recent = it.recent) }
    }

    private fun recent(): List<String> = prefs.getString(RECENT, "").orEmpty().split('\n').filter { it.isNotBlank() }.distinct()

    /** A result was chosen: the words that found it are kept, and the search waits to come back. */
    private fun remember(q: String) {
        val kept = SearchMatch.remember(recent(), q)
        prefs.edit().putString(RECENT, kept.joinToString("\n")).apply()
        _state.update { it.copy(recent = kept) }
        parked = _state.value
    }

    private fun clearRecent() {
        cleared = recent()
        prefs.edit().putString(RECENT, SearchMatch.clearRecent().joinToString("\n")).apply()
        _state.update { it.copy(recent = emptyList(), cleared = true) }
    }

    private fun undoClear() {
        prefs.edit().putString(RECENT, cleared.joinToString("\n")).apply()
        _state.update { it.copy(recent = cleared, cleared = false) }
    }

    private fun scope(s: SearchScope) = _state.update { it.copy(scope = s) }

    private fun folder(f: String?) {
        _state.update { it.copy(folder = f) }
        query(_state.value.query)
    }

    private fun writtenByHq(on: Boolean) {
        _state.update { it.copy(writtenByHq = on) }
        query(_state.value.query)
    }

    private fun tag(t: String?) {
        _state.update { it.copy(tag = t) }
        query(_state.value.query)
    }

    private fun topicTag(t: String?) {
        _state.update { it.copy(topicTag = t) }
        query(_state.value.query)
    }

    private fun query(q: String) {
        job?.cancel()
        val down = down(services.status.value)
        // Matched before the state is updated: a long task list is not walked inside the update, which can run again.
        val tasks = SearchMatch.tasks(sources.tasks, q)
        val helpers = SearchMatch.helpers(sources.helpers, q)
        val chats = if (down) emptyList() else SearchMatch.chats(sources.chats, q, unlocked = example.hq.spike.data.AppLock.token != null)
        val searching = q.isNotBlank()
        _state.update {
            it.copy(
                query = q, tasks = tasks, chats = chats, helpers = helpers, hqDown = down, cleared = false,
                notes = if (searching) it.notes else emptyList(), messages = if (searching) it.messages else emptyList(), topics = if (searching) it.topics else emptyList(), messagesPartial = searching && it.messagesPartial, folders = if (searching) it.folders else null, tagTopic = if (searching) it.tagTopic else null,
                notesFail = if (searching && down) NotesFail.of(services.status.value) else null,
                loading = searching && !down,
                savedAtMs = StartRules.lastAnswer(getApplication()).takeIf { t -> down && t > 0 },
            )
        }
        if (!searching || down) return
        val folder = _state.value.folder
        val byHq = _state.value.writtenByHq
        val tag = _state.value.tag
        val topicTag = _state.value.topicTag
        job = viewModelScope.launch {
            delay(DEBOUNCE_MS)
            // Notes and messages are asked together; each keeps the list it had until its own answer lands.
            val notesAsk = async {
                try { notesFor(q, folder, byHq, tag) } catch (e: HqUnavailable) { null }
            }
            val messagesAsk = async {
                // Two letters at least; an HQ that predates the route (404) simply has no messages to show.
                if (SearchMatch.tidy(q).length < MIN_MESSAGE_CHARS) return@async MessageAnswer.Skipped
                try { MessageAnswer.Found(client.searchMessages(SearchMatch.tidy(q), MESSAGE_HITS, topicTag)) } catch (e: HqUnavailable) {
                    if (e.status == HTTP_NOT_FOUND) MessageAnswer.Skipped else MessageAnswer.Failed
                }
            }
            val answer = notesAsk.await()
            val found = answer?.hits
            val said = messagesAsk.await()
            _state.update { s ->
                if (s.query != q || s.folder != folder || s.writtenByHq != byHq || s.tag != tag || s.topicTag != topicTag) s
                else s.copy(
                    notes = found ?: emptyList(), loading = false, tagTopic = answer?.tag,
                    notesFail = if (found == null || said is MessageAnswer.Failed) NotesFail.of(services.status.value) else null,
                    messages = (said as? MessageAnswer.Found)?.search?.hits ?: emptyList(), messagesPartial = (said as? MessageAnswer.Found)?.search?.partial ?: false,
                    topics = (said as? MessageAnswer.Found)?.search?.topics ?: emptyList(),
                    folders = if (found != null && folder == null) folderCounts(found) else s.folders,
                )
            }
        }
    }

    private class NotesAnswer(val hits: List<SearchHit>, val tag: TagTopic? = null)

    /** The notes for the field: a `#tag` that names a topic gives that topic's notes, anything else is the plain search. */
    private suspend fun notesFor(q: String, folder: String?, byHq: Boolean, tag: String?): NotesAnswer {
        val named = if (sources.topicsOn && !byHq && tag == null) SearchMatch.tagQuery(q) else null
        if (named != null) inTopic(named, folder)?.let { return it }
        return NotesAnswer(plainNotes(q.trim(), NOTE_HITS, folder, byHq, tag))
    }

    private suspend fun plainNotes(q: String, limit: Int, folder: String?, byHq: Boolean, tag: String?): List<SearchHit> =
        client.searchNoteHits(q, limit, folder, byHq, tag).distinctBy { it.path }.map { SearchHit(it.path, it.title.ifBlank { NoteRefs.title(it.path) }, it.notebook, it.snippet) }

    /**
     * The notes of the topic [t] names: all of them with no other word, or the ones among them that the other words find.
     * Null when no topic has that tag (or Topics is off at HQ), so the plain search runs on the whole field.
     */
    private suspend fun inTopic(t: TagQuery, folder: String?): NotesAnswer? {
        val found = try { client.topicDetail(t.tag) } catch (e: HqUnavailable) {
            if (e.status == HTTP_NOT_FOUND || e.status == HTTP_CONFLICT) null else throw e
        }
        val detail = found ?: return null
        val held = client.topicNotes(t.tag, TOPIC_NOTES_MAX)
        val inFolder = folder?.let { "Notebooks/$it/" }
        val mine = held.items.filter { inFolder == null || it.path.startsWith(inFolder) }
        val hits = if (t.rest.isBlank()) {
            mine.map { SearchHit(it.path, it.title.ifBlank { NoteRefs.title(it.path) }, SearchMatch.folderOf(it.path), "") }
        } else {
            val paths = mine.map { it.path }.toSet()
            plainNotes(t.rest, TOPIC_NOTES_MAX, folder, false, null).filter { it.path in paths }
        }
        return NotesAnswer(hits.take(NOTE_HITS), TagTopic(detail.topic.ref, detail.notes?.total ?: held.total, detail.topic.messageCount))
    }

    private sealed interface MessageAnswer {
        data object Skipped : MessageAnswer
        data object Failed : MessageAnswer
        data class Found(val search: example.hq.spike.data.MessageSearch) : MessageAnswer
    }

    /** Notes per top folder from a whole page of hits, or null when HQ cut the list and a count would be wrong. */
    private fun folderCounts(hits: List<SearchHit>): Map<String, Int>? {
        if (hits.size >= NOTE_HITS) return null
        return hits.groupingBy { SearchMatch.folderOf(it.path) }.eachCount().filterKeys { it.isNotBlank() }
    }

    companion object {
        private const val RECENT = "recent"
        private const val DEBOUNCE_MS = 250L
        const val NOTE_HITS = 30
        const val MESSAGE_HITS = 30
        const val MIN_MESSAGE_CHARS = 2
        private const val HTTP_NOT_FOUND = 404
        private const val HTTP_CONFLICT = 409
        private const val TOPIC_NOTES_MAX = 200
    }
}
