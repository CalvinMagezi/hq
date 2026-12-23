package example.hq.spike.ui.chat

import android.app.Application
import android.net.Uri
import android.provider.OpenableColumns
import example.hq.spike.data.HqClient
import example.hq.spike.data.HqUnavailable
import example.hq.spike.ui.chat.blocks.NoteRefs
import java.util.UUID
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext
import example.hq.spike.data.searchNotes

/** What sits around the message field: the plus menu, the note and task pickers, attached items, and files going up. */
class ComposerController(
    private val app: Application,
    private val client: HqClient,
    private val state: MutableStateFlow<ChatUiState>,
    private val scope: CoroutineScope,
) {
    private var search: Job? = null
    private val slots = kotlinx.coroutines.sync.Semaphore(UPLOADS_AT_ONCE)

    fun openAdd() = state.update { it.copy(addOpen = true) }

    fun closeAdd() = state.update { it.copy(addOpen = false) }

    fun openPicker(kind: ContextRef.Kind) {
        state.update { it.copy(addOpen = false, picker = Picker(kind)) }
        runSearch(kind, "", wait = false)
    }

    fun closePicker() {
        search?.cancel()
        state.update { it.copy(picker = null) }
    }

    fun queryPicker(query: String) {
        val kind = state.value.picker?.kind ?: return
        state.update { s -> s.copy(picker = s.picker?.copy(query = query, loading = true, failed = false)) }
        runSearch(kind, query, wait = true)
    }

    private fun runSearch(kind: ContextRef.Kind, query: String, wait: Boolean) {
        search?.cancel()
        search = scope.launch {
            if (wait) delay(SEARCH_WAIT_MS)
            var failed = false
            val found = try {
                if (kind == ContextRef.Kind.Note) {
                    if (query.isBlank()) emptyList() else client.searchNotes(query).map { (path, title, _) -> ContextRef(kind, path, title.ifBlank { NoteRefs.title(path) }) }
                } else {
                    client.searchTasks(query).map { (id, title, _) -> ContextRef(kind, id, title) }
                }
            } catch (e: HqUnavailable) {
                failed = true
                emptyList()
            }
            state.update { s -> s.copy(picker = s.picker?.takeIf { it.kind == kind && it.query == query }?.copy(results = found, loading = false, failed = failed) ?: s.picker) }
        }
    }

    fun choose(item: ContextRef) {
        search?.cancel()
        // The next thing to do is write the question: the message box takes focus and the keyboard comes up.
        state.update { s -> s.copy(picker = null, focusDraft = s.focusDraft + 1, contexts = if (item in s.contexts) s.contexts else (s.contexts + item).takeLast(MAX_CONTEXT)) }
    }

    fun removeContext(item: ContextRef) = state.update { it.copy(contexts = it.contexts - item) }

    /** Takes the files the system picker returned: too big or empty ones become error chips, the rest start uploading. */
    fun addFiles(uris: List<Uri>) {
        scope.launch {
            for (uri in uris) {
                // Asked off the screen's thread: a cloud drive can take seconds to say what a file is called.
                val about = withContext(Dispatchers.IO) { describe(uri) }
                if (state.value.files.size >= MAX_FILES) {
                    state.update { it.copy(notice = Notice("You can attach up to $MAX_FILES files to a message.")) }
                    return@launch
                }
                val reject = when { about.size == 0L -> FileError.Empty; about.size > MAX_BYTES -> FileError.TooBig; else -> null }
                val file = PendingFile(
                    UUID.randomUUID().toString(), uri.toString(), about.name, about.size, about.mime,
                    if (reject == null) FileStatus.Uploading else FileStatus.Failed, reject,
                )
                state.update { it.copy(files = it.files + file) }
                if (reject == null) upload(file.id)
            }
        }
    }

    fun retry(id: String) {
        update(id) { it.copy(status = FileStatus.Uploading, error = null) }
        upload(id)
    }

    fun removeFile(id: String) = state.update { s -> s.copy(files = s.files.filter { it.id != id }) }

    private fun upload(id: String) {
        val file = state.value.files.firstOrNull { it.id == id } ?: return
        scope.launch {
            // Two at a time: a handful of large files read together would not fit in the app's memory.
            val result = slots.withPermit {
                withContext(Dispatchers.IO) {
                    try {
                        Result.success(client.uploadFile(file.name, file.mime, file.size, MAX_BYTES.toLong()) { app.contentResolver.openInputStream(Uri.parse(file.uri)) })
                    } catch (e: Exception) {
                        Result.failure(e)
                    }
                }
            }
            result.onSuccess { saved -> update(id) { it.copy(status = FileStatus.Ready, uploaded = saved, error = null) } }
                .onFailure { e -> update(id) { it.copy(status = FileStatus.Failed, error = if (e.message?.contains("over the limit") == true) FileError.TooBig else FileError.UploadFailed) } }
        }
    }

    private fun update(id: String, change: (PendingFile) -> PendingFile) =
        state.update { s -> s.copy(files = s.files.map { if (it.id == id) change(it) else it }) }

    private class About(val name: String, val size: Long, val mime: String)

    /** What the app that holds the file says about it. One that refuses or fails is no reason to close: the upload then says what went wrong. */
    private fun describe(uri: Uri): About {
        val unnamed = uri.lastPathSegment ?: "file"
        return try {
            val mime = app.contentResolver.getType(uri).orEmpty()
            app.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)?.use { c ->
                if (c.moveToFirst()) About(c.getString(0) ?: "file", if (c.isNull(1)) -1L else c.getLong(1), mime) else null
            } ?: About(unnamed, -1L, mime)
        } catch (e: RuntimeException) {
            android.util.Log.w("hq-composer", "a picked file could not be described: " + e.javaClass.simpleName)
            About(unnamed, -1L, "")
        }
    }

    companion object {
        const val MAX_FILES = 10
        const val MAX_BYTES = 25 * 1024 * 1024
        private const val MAX_CONTEXT = 10
        private const val SEARCH_WAIT_MS = 250L
        private const val UPLOADS_AT_ONCE = 2
    }
}
