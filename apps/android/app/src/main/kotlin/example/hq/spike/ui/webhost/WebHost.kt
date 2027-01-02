package example.hq.spike.ui.webhost

import androidx.annotation.StringRes
import androidx.compose.runtime.staticCompositionLocalOf
import example.hq.spike.R
import example.hq.spike.HubService
import java.net.URI
import java.net.URISyntaxException

/** The web app's pages the app shows inside its own screen: the only ones the host will load. */
enum class WebPage(val slug: String, @StringRes val title: Int, @StringRes val subtitle: Int, val path: String, val embed: Boolean = true) {
    Usage("usage", R.string.place_usage, R.string.web_line_usage, "/settings/spending"),
    Board("board", R.string.web_board, R.string.web_line_board, "/tasks?view=board"),
    Timeline("timeline", R.string.web_timeline, R.string.web_line_timeline, "/tasks?view=timeline"),
    Goals("goals", R.string.web_goals, R.string.web_line_goals, "/goals"),
    /** Notes and tasks as one picture; a tap there opens the app's own note or task screen. */
    Graph("graph", R.string.web_graph, R.string.web_line_graph, "/graph"),
    /** What helpers and connections did, and what can get in. */
    Activity("activity", R.string.web_activity, R.string.web_line_activity, "/activity"),
    /** A computer's screen, to see it and to click and type on it. */
    Screen("screen", R.string.web_screen, R.string.web_line_screen, "/screen"),
    /** Text sent from one device, to copy on this one. */
    Send("send", R.string.web_send, R.string.web_line_send, "/send"),
    /** Only opened from the Public address screen, with the pending request as its entry. */
    Connect("connect", R.string.web_connect, R.string.web_line_connect, "/connect"),
    /**
     * Another paired phone's whole web app, shown through the bridge while this device shows that HQ. It fills the screen with no
     * bar of the app's own, so it looks like that phone; [title] and [subtitle] are only for its failure words.
     */
    Hub("hub", R.string.web_hub, R.string.web_line_hub, "/", embed = false);

    companion object {
        fun fromSlug(slug: String?): WebPage? = entries.firstOrNull { it.slug == slug?.lowercase() }
    }
}

/** Where a screen asks for one of those pages to open; set once by the shell. */
val LocalOpenWeb = staticCompositionLocalOf<(WebPage) -> Unit> { {} }

/** What the host decides without a WebView in hand, so it can be tested. */
object WebHost {
    val ORIGIN = "http://127.0.0.1:${HubService.PORT}"
    const val TOKEN_KEY = "hq-web-token"
    private const val EMBED = "embed=1"

    /** The address to load: the page, with the flag that hides the web app's own header, bars and overlays. */
    fun url(page: WebPage, origin: String = ORIGIN): String =
        if (!page.embed) origin + page.path else origin + page.path + (if ('?' in page.path) "&" else "?") + EMBED

    /** The Screen page opened on one computer or phone ([id] as `GET /api/screen/activity` names it). */
    fun screenEntry(id: String): String = WebPage.Screen.path + "?on=" + java.net.URLEncoder.encode(id, "UTF-8") + "&" + EMBED

    /** The Goals page opened on one goal. */
    fun goalEntry(id: String): String = WebPage.Goals.path + "?id=" + java.net.URLEncoder.encode(id, "UTF-8") + "&" + EMBED

    /** The path the mirrored web app asks for to go back to this device's own HQ (`lib/mirror.ts`); nothing serves it. */
    const val LEAVE_MIRROR_PATH = "/__hq/own"

    /** True when [url] is the mirrored page asking to leave. */
    fun leavesMirror(url: String?, origin: String): Boolean {
        val u = try { URI(url ?: return false) } catch (e: URISyntaxException) { return false }
        return allows(url, origin) && u.path == LEAVE_MIRROR_PATH
    }

    /** The mirrored page asking for a talk, which this device holds with the HQ it shows (`lib/mirror.ts`). */
    const val TALK_PATH = "/__hq/talk"

    fun asksTalk(url: String?, origin: String): Boolean {
        val u = try { URI(url ?: return false) } catch (e: URISyntaxException) { return false }
        return allows(url, origin) && u.path == TALK_PATH
    }

    /**
     * Tells the web app it is mirrored, before it runs, so it offers the way back in its Settings, and that this app can hold a
     * talk, so it offers that too. Kept for the tab's life.
     */
    const val MIRROR_SCRIPT = "sessionStorage.setItem('hq-mirror','1');sessionStorage.setItem('hq-mirror-talk','1')"

    /** Tells the mirrored page how this device reaches that HQ (`lib/mirror.ts`, `useMirrorLink`). */
    fun linkScript(path: String, rttMs: Long?, heardSecs: Long?): String {
        val known = if (path == "direct" || path == "relay") path else "none"
        val json = """{"path":"$known","rtt_ms":$rttMs,"heard_secs":$heardSecs}"""
        return "sessionStorage.setItem('hq-mirror-link', ${jsString(json)});window.dispatchEvent(new Event('hq-mirror-link'))"
    }

    /** Leaves words for the mirrored page's chat box (`lib/mirror.ts`); the page takes them once. */
    fun wordsScript(words: String): String = "sessionStorage.setItem('hq-mirror-words', ${jsString(words)})"

    /** 1 when the page took the words. If it did not (an older HQ, or a page that never loaded), they are taken back. */
    const val WORDS_TAKEN_SCRIPT = "(function(){if(document.documentElement.getAttribute('data-mirror-words'))return 1;" +
        "sessionStorage.removeItem('hq-mirror-words');return 0})()"

    /** Reads whether the loaded page does offer that way back: an older HQ on the other phone does not. */
    const val OFFERS_LEAVE_SCRIPT = "document.documentElement.getAttribute('data-mirror')"

    private const val AUTHORIZE_PATH = "/oauth/authorize"

    /**
     * The page to load for the address Claude's Connect button sent the browser to (it points at this phone's own loopback,
     * which another computer cannot reach): only the path and query are kept, and only for the authorize request.
     */
    fun connectEntry(pasted: String): String? {
        val u = try { URI(pasted.trim()) } catch (e: URISyntaxException) { return null }
        if (u.scheme != "http" || (u.host != "127.0.0.1" && u.host != "localhost") || u.path != AUTHORIZE_PATH) return null
        return u.rawPath + (u.rawQuery?.let { "?$it" } ?: "")
    }

    /**
     * True for a link the Graph page hands back to the app, to open a note or a task in the app's own screen. No other page
     * gets this, and a link still only navigates ([example.hq.spike.ui.shell.Links]).
     */
    fun opensHere(page: WebPage, url: String): Boolean =
        page == WebPage.Graph && (url.startsWith("hq://notes/") || url.startsWith("hq://tasks/"))

    /** Only the local hq loads in the host; anything else opens in the browser. */
    fun allows(url: String?, origin: String = ORIGIN): Boolean {
        val u = try { URI(url ?: return false) } catch (e: URISyntaxException) { return false }
        return u.scheme == "http" && u.host == "127.0.0.1" && u.port == portOf(origin) && !isHome(u.path)
    }

    /** The port of a loopback origin such as `http://127.0.0.1:5678`; -1 when it has none. */
    private fun portOf(origin: String): Int = try { URI(origin).port } catch (e: URISyntaxException) { -1 }

    /** The retired web Home: a link to it inside a page does not load, and the shell opens Notes instead. */
    fun isHome(path: String?): Boolean = path == "/vault" || path?.startsWith("/vault/") == true

    /** True for a local address the host refuses only because it is the retired Home. */
    fun opensNotes(url: String?, origin: String = ORIGIN): Boolean {
        val u = try { URI(url ?: return false) } catch (e: URISyntaxException) { return false }
        return u.scheme == "http" && u.host == "127.0.0.1" && u.port == portOf(origin) && isHome(u.path)
    }

    /** Only a web link goes to the browser; a link for another app (an intent: address, a file) is dropped. */
    fun opensInBrowser(url: String?): Boolean {
        val scheme = try { URI(url ?: return false).scheme?.lowercase() } catch (e: URISyntaxException) { return false }
        return scheme == "https" || scheme == "http" || scheme == "mailto"
    }

    /** The script that gives the page its sign-in before it runs: the token goes into the page's own storage, never into the address. */
    fun tokenScript(token: String): String = "localStorage.setItem('$TOKEN_KEY', ${jsString(token)})"

    /** A JavaScript string literal that cannot be closed early whatever it holds. */
    fun jsString(s: String): String = buildString {
        append('"')
        for (ch in s) when {
            ch == '"' || ch == '\\' -> append('\\').append(ch)
            ch == '<' || ch == '>' || ch == ' ' || ch == ' ' || ch.code < 0x20 -> append("\\u%04x".format(ch.code))
            else -> append(ch)
        }
        append('"')
    }
}
