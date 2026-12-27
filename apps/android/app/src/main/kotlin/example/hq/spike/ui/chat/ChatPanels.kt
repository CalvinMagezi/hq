package example.hq.spike.ui.chat

import example.hq.spike.ui.chat.blocks.Attachment
import example.hq.spike.ui.chat.blocks.Block
import example.hq.spike.ui.chat.blocks.ChartSpec

/** A note or task attached to the next message. [ref] is the vault path of a note or the display id of a task. */
data class ContextRef(val kind: Kind, val ref: String, val label: String) {
    enum class Kind { Note, Task }
}

enum class FileStatus { Uploading, Ready, Failed }

/** Why a file chip failed; the words come from the catalogue. */
enum class FileError { TooBig, Empty, UploadFailed }

/** A file picked for the next message, from pick to upload result. [uri] stays so a failed upload can be tried again. */
data class PendingFile(
    val id: String,
    val uri: String,
    val name: String,
    val size: Long,
    val mime: String,
    val status: FileStatus,
    val error: FileError? = null,
    val uploaded: Attachment? = null,
) {
    /** A failed upload can be tried again; a file that is too big or empty cannot. */
    val retryable: Boolean get() = status == FileStatus.Failed && uploaded == null && error == FileError.UploadFailed
}

/** The note or task picker: what is typed and what matched. */
data class Picker(val kind: ContextRef.Kind, val query: String = "", val results: List<ContextRef> = emptyList(), val loading: Boolean = true,
    /** HQ could not be reached for this search: the sheet says so instead of "Nothing matches that". */
    val failed: Boolean = false,
)

sealed interface Page {
    /** [formatted] for a reply, which is drawn as it was on screen; the owner's own words stay as typed. */
    data class SelectText(val text: String, val formatted: Boolean = false) : Page
    data class Chart(val spec: ChartSpec) : Page
    data class Table(val table: Block.Table, val caption: String) : Page
    /** A picture or a canvas board over the whole screen, to zoom into. */
    data class Picture(val source: example.hq.spike.ui.chat.blocks.PictureSource) : Page
}

/** A note open in the sheet. [savedAge] is "just now", "3m ago" and so on when a reply in this chat wrote it, else null. */
data class NoteSheet(
    val path: String,
    val title: String,
    val trail: String,
    val body: String,
    val truncated: Boolean,
    val savedAge: String?,
    val pinned: Boolean = false,
    /** The note's hash when it was read, sent back with a save so HQ can tell it changed meanwhile. */
    val hash: String? = null,
    /** Who wrote this version (you, hq, import), `new` or `changed` until the owner has looked, the one line that says why it exists, and its front-matter tags. */
    val writtenBy: String = example.hq.spike.data.WRITTEN_BY_YOU,
    val review: String? = null,
    val why: String? = null,
    val tags: List<String> = emptyList(),
    /** The topics the note is in (Vault V3), drawn as chips under its path; null while Topics is off, so no chip and no Add to a topic. */
    val topics: List<example.hq.spike.data.TopicRef>? = null,
    /** The chat message whose turn wrote this version; the line that says why opens the chat there. Null when HQ did not record one. */
    val turn: String? = null,
)

enum class ExportGroup(val label: String) { Document("Document"), Picture("Picture"), Tables("Tables in this note") }

/** The formats the web app offers, in the board's order, each with the plain words under it. [word] is how a message names the file ("Making your PDF"). */
enum class ExportFormat(val key: String, val label: String, val blurb: String, val ext: String, val group: ExportGroup, val word: String) {
    Pdf("pdf", "PDF document", "Best for printing and sending", ".pdf", ExportGroup.Document, "PDF"),
    Docx("docx", "Word document", "Opens in Word", ".docx", ExportGroup.Document, "Word document"),
    Html("html", "Web page", "Opens in a browser", ".html", ExportGroup.Document, "web page"),
    Markdown("md", "Markdown", "Plain text with the marks", ".md", ExportGroup.Document, "Markdown file"),
    Png("png", "Whole note as one image", "One tall picture", ".png", ExportGroup.Picture, "picture"),
    Svg("svg", "Sharp at any size", "A vector image", ".svg", ExportGroup.Picture, "image"),
    Xlsx("xlsx", "Excel workbook", "Opens in Excel", ".xlsx", ExportGroup.Tables, "Excel workbook"),
    Csv("csv", "CSV", "Opens in any spreadsheet", ".csv", ExportGroup.Tables, "CSV file"),
    Json("json", "JSON", "For programs", ".json", ExportGroup.Tables, "JSON file"),
}

data class ExportNote(val path: String, val title: String, val tables: Int)

/** Where an export stands: picking a format, being made on hq, ready to send or keep, or failed. */
sealed interface ExportState {
    val note: ExportNote

    data class Choosing(override val note: ExportNote) : ExportState
    data class Making(override val note: ExportNote, val format: ExportFormat) : ExportState
    data class Ready(override val note: ExportNote, val format: ExportFormat, val name: String, val mime: String, val file: String, val size: Long) : ExportState
    data class Failed(override val note: ExportNote, val format: ExportFormat, val reason: String) : ExportState
}

/** A line at the bottom of the screen, with an optional action word (Undo) and custom timeout. */
data class Notice(
    val text: String,
    val action: String? = null,
    val timeoutMs: Long? = null,
    /** For the star toast: the message whose star Undo takes off, and the word that opens the Shelf. */
    val undoStar: String? = null,
    val shelf: String? = null,
    /** For a note just saved from a message: the path the action word opens. */
    val openNote: String? = null,
    /** For a topic change: the event the action word undoes. */
    val undoTopic: Long? = null,
)
