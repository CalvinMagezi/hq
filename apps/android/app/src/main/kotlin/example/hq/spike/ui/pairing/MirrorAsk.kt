package example.hq.spike.ui.pairing

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import example.hq.spike.ui.shell.LinkTarget
import example.hq.spike.ui.shell.Place
import example.hq.spike.ui.webhost.WebPage

/** What the app wants shown in the other device's HQ: a place in its web app and, from the capture sheet, words for its chat box. */
object MirrorAsk {
    /** [turn] grows with each ask, so asking for the same place twice still goes there. */
    data class Ask(val path: String, val words: String? = null, val turn: Int = 0)

    var ask by mutableStateOf<Ask?>(null)
        private set
    private var turns = 0

    fun open(path: String, words: String? = null) {
        ask = Ask(path, words?.takeIf { it.isNotBlank() }, ++turns)
    }

    /** The page has the words of [turn]: a later load must not put them in again. */
    fun handed(turn: Int) {
        ask?.let { if (it.turn == turn) ask = it.copy(words = null) }
    }

    fun clear() {
        ask = null
    }

    /** The web app's address for [link]. Its ids and note paths were already checked when the link was read. */
    fun pathOf(link: LinkTarget): String {
        link.web?.let(WebPage::fromSlug)?.let { return it.path }
        val under = { front: String -> link.id?.let { "$front/$it" } ?: front }
        return when (link.place) {
            Place.Chat -> link.id?.let { "/chat/$it" } ?: if (link.compose) "/chat?compose=1" else "/chat"
            Place.Topics -> under("/topics")
            Place.Work -> "/work"
            Place.Inbox -> under("/inbox")
            Place.Tasks -> if (link.away) "/tasks/away" else under("/tasks")
            Place.Helpers -> under("/helpers")
            Place.Notes -> link.noteId?.let { "/notes/n/$it" } ?: link.path?.let { "/notes/" + segments(it) } ?: "/notes"
        }
    }

    private fun segments(path: String): String = path.split('/').joinToString("/") { java.net.URLEncoder.encode(it, "UTF-8").replace("+", "%20") }
}
