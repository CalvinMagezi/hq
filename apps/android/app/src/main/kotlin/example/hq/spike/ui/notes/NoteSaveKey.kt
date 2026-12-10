package example.hq.spike.ui.notes

import java.util.UUID

/**
 * The id a new note's Save carries, so a Save sent again after a link failed makes the note once: HQ answers a repeated id with the
 * note it already made. The id follows the words, so a note changed before the second Save is a new note (not the first one's old
 * words), and it follows the editor session, so the same words written later, after the first note was deleted, are made again.
 */
object NoteSaveKey {
    fun of(session: String, folder: String, title: String, text: String): String =
        "ed-" + UUID.nameUUIDFromBytes("$session\n$folder\n$title\n$text".toByteArray(Charsets.UTF_8))
}
