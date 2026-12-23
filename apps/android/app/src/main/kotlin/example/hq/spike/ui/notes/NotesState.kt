package example.hq.spike.ui.notes

import androidx.compose.ui.text.input.TextFieldValue
import example.hq.spike.data.HqClient
import example.hq.spike.data.Topic
import example.hq.spike.data.TopicDetail
import example.hq.spike.data.TopicNote
import example.hq.spike.data.TopicRef
import example.hq.spike.data.HqClient.NoteItem
import example.hq.spike.ui.chat.ExportState
import example.hq.spike.ui.chat.Notice
import example.hq.spike.ui.chat.NoteSheet
import example.hq.spike.ui.chat.blocks.NoteRefs

/** The reader's path for a note link by id that names no note: its name is not known. */
const val UNKNOWN_NOTE = ""

/** The one action an Undo snackbar can take back. */
sealed interface PendingUndo {
    data object None : PendingUndo

    /** "Make a task" added task [id] for the note at [note]. */
    data class TaskAdded(val id: String, val note: String) : PendingUndo

    /** The note went to the Trash at [trashPath]. */
    data class NoteDeleted(val trashPath: String) : PendingUndo

    /** The note moved from [from] to [to]; moving it back undoes it. */
    data class NoteMoved(val from: String, val to: String) : PendingUndo

    /** A note or folder joined or left a topic; undoing is the topic event [event] (the same Undo every topic action has). */
    data class TopicChange(val event: Long) : PendingUndo
}

/** A page pushed over the Notes home. Back pops one. */
sealed interface NotesRoute {
    data class Folder(val path: String) : NotesRoute
    data class Reader(val path: String) : NotesRoute
    data class Write(val path: String?) : NotesRoute
    data object Trash : NotesRoute

    /** The messages starred in the chat. */
    data object Starred : NotesRoute

    /** What the notes check found, with a repair beside each thing HQ can fix. */
    data object Health : NotesRoute

    /** Every pinned note, by project. */
    data object Pins : NotesRoute

    /** A topic seen from the Vault: its notes and folders (board V-Phone-Area). */
    data class Topic(val ref: TopicRef) : NotesRoute
}

enum class AreaPhase { Loading, Ready, Failed, Gone }

/** A topic's page in the Vault. [notes] is what has been read so far of [total]; [partial] means HQ's note index is still filling. */
data class AreaView(
    val ref: TopicRef,
    val phase: AreaPhase = AreaPhase.Loading,
    val detail: TopicDetail? = null,
    val notes: List<TopicNote> = emptyList(),
    val total: Int = 0,
    val partial: Boolean = false,
    val paging: Boolean = false,
)

/**
 * The sheet that puts a note, or a folder, in a topic. [path] is the note or the folder; [topics] is the open topics to choose from
 * (null while they load, [failed] when HQ did not answer); [busy] while a choice is being sent.
 */
data class TopicPick(val path: String, val folder: Boolean, val topics: List<Topic>? = null, val failed: Boolean = false, val busy: Boolean = false)

/** What the reader is showing for a note: still fetching, ready, gone (a 404), or HQ not answering. */
sealed interface ReaderPhase {
    data object Loading : ReaderPhase
    data class Ready(val note: NoteSheet, val edited: String) : ReaderPhase
    data object Gone : ReaderPhase
    data object Failed : ReaderPhase
}

data class TrashView(val loaded: Boolean = false, val failed: Boolean = false, val items: List<HqClient.TrashedNote> = emptyList(), val retentionDays: Int = 30, val open: Map<String, String> = emptyMap(), val busy: Set<String> = emptySet())

/** The starred messages page: the list, and the whole text of the ones the owner opened (by message id). */
data class StarredView(
    val loaded: Boolean = false,
    val failed: Boolean = false,
    val items: List<example.hq.spike.data.SavedMessage> = emptyList(),
    val open: Map<String, String> = emptyMap(),
    val busy: Set<String> = emptySet(),
)

/** A folder's listing; [mtimes] holds when each note changed (empty from an HQ that does not say), for the newest-first order. */
data class FolderView(
    val path: String, val folders: List<Pair<String, Int>> = emptyList(), val notes: List<String> = emptyList(), val loading: Boolean = true, val mtimes: Map<String, String> = emptyMap(),
    /** The topics the folder is in; null while Topics is off or on an HQ without them, so no chip is drawn. */
    val topics: List<TopicRef>? = null,
    /** HQ did not answer for this folder: the page says so, instead of "Nothing in this folder". */
    val failed: Boolean = false,
)

/**
 * The sheet the path bar's down arrow opens. [counts] is every folder with the notes in it (null while it loads, [failed]
 * when HQ did not answer). [moving] is the folder list for Move this note; [pick] is the folder chosen there, waiting for Move.
 */
data class PathSheetView(
    val counts: Map<String, Int>? = null,
    val failed: Boolean = false,
    val moving: Boolean = false,
    val pick: MovePick? = null,
    val busy: Boolean = false,
)

/** [folder] was chosen to move a note into; [referrers] is how many notes link to it (null until HQ says). */
data class MovePick(val folder: String, val referrers: Int? = null)

/** Which pins HQ reads, as it says (docs/PINNED_NOTES.md). [cap] is the most it loads into a chat; [unlisted] are reads in HQ's own folders that the pinned list does not carry. */
data class PinReads(val cap: Int = 0, val unlisted: List<example.hq.spike.data.PinRead> = emptyList())

data class SearchHit(val path: String, val title: String, val notebook: String, val snippet: String)


enum class SaveStatus { Saved, Unsaved, Saving, Failed }

/** A save HQ refused: [theirs] is their text once the owner asked to see it. */
data class Conflict(val by: String?, val theirs: String? = null, val busy: Boolean = false)

data class WriteState(
    val path: String?,
    val folder: String,
    val title: String,
    val text: TextFieldValue,
    val original: String,
    val preview: Boolean = false,
    val status: SaveStatus = SaveStatus.Saved,
    val chooser: Boolean = false,
    val leaving: Boolean = false,
    /** The hash the note had when the editor opened; null for a new note or an older HQ. */
    val base: String? = null,
    /** Set when HQ refused the save because the note changed elsewhere. */
    val conflict: Conflict? = null,
    /** Names this editor session, so a Save sent twice by a failing link makes one note ([NoteSaveKey]). */
    val session: String = java.util.UUID.randomUUID().toString(),
    /** The folder the editor was opened in. Its draft stays under it when another folder is picked, so a saved note leaves no draft behind. */
    val openedIn: String = folder,
) {
    val isNew: Boolean get() = path == null
    val dirty: Boolean get() = text.text != original || (isNew && title.isNotBlank())

    /** The note as the leave dialog names it. */
    val leaveName: String get() = title.ifBlank { path?.substringAfterLast('/')?.removeSuffix(".md").orEmpty() }
}

data class NotesUi(
    val loaded: Boolean = false,
    val offline: Boolean = false,
    val recent: List<NoteItem> = emptyList(),
    val pinned: List<NoteItem> = emptyList(),
    val pinReads: PinReads = PinReads(),
    val folders: List<String> = emptyList(),
    /** How many open matters HQ lists; null when it has written no such note yet, so the home draws no row. */
    val matters: Int? = null,
    val starred: StarredView = StarredView(),
    val stack: List<NotesRoute> = emptyList(),
    /** The page under the stack was opened from the chat: its bar says Chat and Back returns to the thread. */
    val fromChat: Boolean = false,
    val folder: FolderView? = null,
    val reader: ReaderPhase = ReaderPhase.Loading,
    val write: WriteState? = null,
    val menu: Boolean = false,
    /** The About this note sheet, when open. */
    val about: AboutView? = null,
    val export: ExportState? = null,
    val notice: Notice? = null,
    val trash: TrashView = TrashView(),
    /** What the one Undo snackbar on screen would take back. A new action replaces it, so the line and the Undo never disagree. */
    val pending: PendingUndo = PendingUndo.None,
    /** Notes the owner opened or kept on this phone: a refresh that was already in flight must not bring their New or Changed mark back. */
    val seenLocally: Set<String> = emptySet(),
    /** How many notes the Trash holds, for its chip; zero draws no number. */
    val trashCount: Int = 0,
    /** HQ filed or changed something the owner has not seen, for the dot on Vault. */
    val hasNew: Boolean = false,
    /** The dot was cleared by opening Vault; a note HQ files later brings it back. */
    val dotCleared: Boolean = false,
    /** How a folder page lists its notes, and the order previous and next follow. */
    val sort: FolderSort = FolderSort.Newest,
    /** The folder the open note sits in, for previous and next. Separate from [folder], which belongs to a folder page. */
    val nearby: FolderView? = null,
    /** The path bar's down-arrow sheet, when open. */
    val pathSheet: PathSheetView? = null,
    /** A topic open from the Vault, and the topics on the home row (open ones only; empty draws no row). */
    val area: AreaView? = null,
    val topicRow: List<TopicRef> = emptyList(),
    /** The sheet that adds a note or a folder to a topic. */
    val topicPick: TopicPick? = null,
    /** The full folder list opened by the More chip. */
    val foldersOpen: Boolean = false,
    /** The New sheet. */
    val newOpen: Boolean = false,
    /** The first read is taking longer than [VaultRules.SLOW_MS]. */
    val slow: Boolean = false,
    /** The last read failed with HQ answering badly, as opposed to HQ being off ([offline]). */
    val error: Boolean = false,
    /** What the notes check found; null until it has run, or when this HQ has no such check. */
    val health: VaultHealth? = null,
    /** A fix or an undo for the notes check is running. */
    val healthBusy: Boolean = false,
    /** HQ has the `explainer-request` skill, so the note menu offers Make an explainer video. */
    val canExplain: Boolean = false,
) {

    val top: NotesRoute? get() = stack.lastOrNull()

    /** The bar names the chat only on the first note page, the one the chat opened; a link followed from it goes back one page at a time. */
    val chatBack: Boolean get() = fromChat && stack.size == 1 && top is NotesRoute.Reader

    /** The quiet dot on Vault in the bar. Never a number. */
    val dot: Boolean get() = hasNew && !dotCleared

    /** The folders directly under Notebooks, Inbox first, for the chips on the home screen. */
    val topFolders: List<String> get() = folders.map { it.removePrefix("Notebooks/").substringBefore('/') }.filter { it.isNotBlank() }.distinct()
}

/** The task "Make a task" adds: the note's title, its path as the description (a task has no link field), and the path as the repeat key. */
internal fun noteTaskBody(path: String, title: String): org.json.JSONObject =
    org.json.JSONObject().put("title", title.ifBlank { NoteRefs.title(path) }).put("description", path).put("space_id", "personal").put("initiative", "Inbox").put("created_by", "operator").put("external_id", "note:$path")
