package example.hq.spike.ui.chat

import android.app.Application
import android.content.ActivityNotFoundException
import android.content.Intent
import androidx.core.content.FileProvider
import example.hq.spike.R
import example.hq.spike.data.HqClient
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.NoteNotFound
import example.hq.spike.data.download
import example.hq.spike.data.note
import example.hq.spike.data.pinned
import example.hq.spike.data.setPinned
import example.hq.spike.ui.chat.blocks.Attachment
import example.hq.spike.ui.chat.blocks.Block
import example.hq.spike.ui.chat.blocks.NoteRefs
import example.hq.spike.ui.chat.blocks.PictureSource
import example.hq.spike.ui.chat.blocks.Pictures
import example.hq.spike.ui.chat.blocks.StepCards
import example.hq.spike.ui.page.SealedPage
import java.io.File
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import org.json.JSONException
import org.json.JSONObject

/** Notes and files opened from the chat: the note sheet and its pin, an attached file, a file made in another format, a table page. */
class NoteFileController(
    private val app: Application,
    private val client: HqClient,
    private val state: MutableStateFlow<ChatUiState>,
    private val scope: CoroutineScope,
) {
    /** Fetches the note first and opens the sheet when it is in hand, so a chip can say "Opening…" and a missing note never flashes an empty sheet. */
    fun open(path: String) {
        // A link to a picture HQ made is a picture to look at, not a note to read.
        if (Pictures.isPicture(path)) { show(PictureSource.VaultFile(Pictures.at(path))); return }
        val s = state.value
        if (path in s.missingNotes) { state.update { it.copy(notice = Notice(NOTE_GONE)) }; return }
        if (s.openingNote != null) return
        state.update { it.copy(openingNote = path) }
        scope.launch {
            // Asked for beside the note and not waited on: HQ reads every pinned note to answer, and only the menu's Pin word needs it.
            val pins = async { try { client.pinned() } catch (e: HqUnavailable) { null } }
            try {
                val body = client.note(path)
                state.update { st ->
                    val writer = st.messages.lastOrNull { m -> StepCards.of(m.tools).written.any { it.path == body.path } }
                    val age = writer?.let { if (it.createdAt.isBlank()) "just now" else ChatTime.since(it.createdAt) }
                    val sheet = NoteSheet(body.path, NoteRefs.title(body.path), NoteRefs.folderTrail(body.path), body.content, body.truncated, age, false)
                    st.copy(openingNote = null, note = sheet)
                }
                if (pins.await()?.contains(body.path) == true) state.update { st -> st.copy(note = st.note?.takeIf { it.path == body.path }?.copy(pinned = true) ?: st.note) }
            } catch (e: NoteNotFound) {
                state.update { it.copy(openingNote = null, missingNotes = it.missingNotes + path, notice = Notice(NOTE_GONE)) }
            } catch (e: HqUnavailable) {
                state.update { it.copy(openingNote = null, notice = Notice("Couldn\'t open the note. HQ didn\'t answer in time. Try again.")) }
            }
        }
    }

    fun togglePin() {
        val sheet = state.value.note ?: return
        val pin = !sheet.pinned
        state.update { it.copy(noteMenu = false) }
        scope.launch {
            try {
                client.setPinned(sheet.path, pin)
                state.update { s -> s.copy(note = s.note?.takeIf { it.path == sheet.path }?.copy(pinned = pin) ?: s.note, notice = Notice(if (pin) "Pinned to the top of the Vault" else "Unpinned")) }
            } catch (e: HqUnavailable) {
                state.update { it.copy(notice = Notice("Couldn\'t change the pin. HQ didn\'t answer in time. Try again.")) }
            }
        }
    }

    /** The note joins the next message as a chip; HQ reads only what is attached. */
    fun askAbout(path: String) {
        val item = ContextRef(ContextRef.Kind.Note, path, NoteRefs.title(path))
        state.update { it.copy(contexts = if (item in it.contexts) it.contexts else it.contexts + item, note = null) }
    }

    fun show(source: PictureSource) {
        state.update { it.copy(page = Page.Picture(source), used = null) }
    }

    /** A picture opens full screen here; any other file goes to the app that reads it. */
    fun openFile(file: Attachment) {
        if (Pictures.isPicture(file.name)) show(PictureSource.VaultFile(file)) else openOutside(file)
    }

    /** Fetches the file to the app's cache and hands it to whichever app opens that kind of file. */
    fun openOutside(file: Attachment) {
        scope.launch {
            try {
                val dest = File(app.cacheDir, "chat-files/${file.name.replace('/', '_')}")
                client.download(file.path, dest)
                if (SealedPage.isPage(file.name)) {
                    SealedPage.open(app, dest)
                    return@launch
                }
                val uri = FileProvider.getUriForFile(app, "${app.packageName}.files", dest)
                val view = Intent(Intent.ACTION_VIEW).setDataAndType(uri, file.mime.ifBlank { "*/*" })
                    .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
                app.startActivity(view)
            } catch (e: HqUnavailable) {
                state.update { it.copy(notice = Notice("Couldn\'t fetch the file. HQ didn\'t answer in time. Try again.")) }
            } catch (e: ActivityNotFoundException) {
                state.update { it.copy(notice = Notice("No app on this phone can open that file.")) }
            }
        }
    }

    /** Makes the file in this format on HQ, fetches it, and hands it to the share sheet (which also saves to Files or Drive). */
    fun exportFile(file: Attachment, format: String) {
        val note = file.note ?: return
        scope.launch {
            try {
                state.update { it.copy(notice = Notice(app.getString(R.string.chat_file_exporting))) }
                val made = client.postJson("/api/suite/export", JSONObject().put("path", note).put("format", format))
                val entry = made.getJSONArray("files").getJSONObject(0)
                val name = entry.getString("name")
                val dest = File(app.cacheDir, "chat-files/${name.replace('/', '_')}")
                client.download(entry.getString("path"), dest)
                val uri = FileProvider.getUriForFile(app, "${app.packageName}.files", dest)
                val send = Intent(Intent.ACTION_SEND).setType(entry.optString("mime", "").ifBlank { "*/*" })
                    .putExtra(Intent.EXTRA_STREAM, uri).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                app.startActivity(Intent.createChooser(send, name).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                state.update { it.copy(notice = made.optString("fidelity", "").takeIf { it.isNotBlank() }?.let { text -> Notice(text) }) }
            } catch (e: HqUnavailable) {
                state.update { it.copy(notice = Notice(app.getString(R.string.chat_file_export_failed))) }
            } catch (e: JSONException) {
                state.update { it.copy(notice = Notice(app.getString(R.string.chat_file_export_failed))) }
            }
        }
    }

    fun openTable(table: Block.Table) {
        val title = state.value.title
        val caption = "$title · ${table.rows.size} rows · ${table.headers.size} columns"
        state.update { it.copy(page = Page.Table(table, caption)) }
    }

    private companion object {
        const val NOTE_GONE = "That note is not in your Vault any more"
    }
}
