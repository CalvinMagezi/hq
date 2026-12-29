package example.hq.spike.voice

import android.content.ComponentName
import android.content.Context
import android.net.Uri
import org.json.JSONObject
import java.net.URI
import java.net.URISyntaxException
import java.util.Locale

/**
 * What the app under the sheet says it is showing: one web address, and a title for the chip. The address goes into the question
 * as one visible line and nothing here is saved. The screen's words are held apart ([ScreenText]) and need the owner's tap.
 */
data class ScreenContext(val address: String, val host: String, val title: String?, val at: Long) {
    /** The chip's words: the page's own title when the app gave one, else where it is from. */
    fun chip(): String = title ?: host
}

/** Which presses give HQ an address, and the shape an address must have. Pure, so a test can pin every rule. */
object ScreenContextRules {
    private const val MAX_ADDRESS = 400
    private const val MAX_TITLE = 100

    /** Packages whose screens are never looked at, however the app answers. Words, so a bank HQ has never heard of is still covered.
     * Banks, mobile money and money apps whose names say none of the plain words are listed one by one. */
    private val DENIED_WORDS = listOf(
        "bank", "wallet", "momo", "money", "pay", "finance", "bitwarden", "keepass", "lastpass", "1password",
        "agilebits", "dashlane", "authenticator", "proton.android.pass",
        "dfcu", "absa", "stanbic", "stanchart", "standardchartered", "centenary", "equity", "kcb", "pesa", "airtel", "mtn1app", "wendi",
        "nssf", "chipper", "eversend", "squareup", "cash", "transferwise", "revolut", "remitly", "sendwave", "robinhood", "binance",
        "coinbase", "kraken", "bybit", "kucoin", "metamask", "crypto", "invest", "loan", "credit", "oneauth", "okta", "authy",
        "duosecurity", "twofas", "aegis", "nordpass", "enpass", "roboform", "callpod", "samsungpass", "securefolder",
        "launcher", "systemui", "keyguard", "lockscreen",
    )

    /** The words above that name parts of Android rather than somebody's secrets. A screen being driven has to pass through them. */
    private val WAY_THROUGH = setOf("launcher", "systemui", "keyguard", "lockscreen")

    /**
     * Whether HQ is kept out of an app while it drives the screen: the money, password and code words, and HQ's own app and key
     * store, where approvals and keys are. The same rule as a phone on a computer's cable (hq-host `phone_allow::drive_denied`).
     */
    fun deniedToDrive(pkg: String, own: String): Boolean {
        val p = pkg.lowercase(Locale.ROOT)
        val ours = listOf(own.lowercase(Locale.ROOT), "online.agenthq.app", "online.agenthq.keys")
        return ours.any { p == it || p.startsWith("$it.") } || DENIED_WORDS.any { it !in WAY_THROUGH && it in p }
    }

    /** Parameter names that make an address a key to something private (a reset link, a signed download). Such an address is not attached. */
    private val SECRET_PARAMS = listOf("token", "secret", "passw", "auth", "sig", "otp", "session", "access_key", "apikey", "api_key")

    fun denied(pkg: String?, own: String): Boolean {
        val p = pkg?.lowercase(Locale.ROOT) ?: return false
        return p == own.lowercase(Locale.ROOT) || DENIED_WORDS.any { it in p }
    }

    /** The address as it will be sent, or null when it must not be: not http or https, has a login in it, carries a secret, or is too long. */
    fun cleanAddress(raw: String?): Pair<String, String>? {
        val text = raw?.trim().orEmpty()
        if (text.isEmpty() || text.length > MAX_ADDRESS || text.any { it.isWhitespace() || it.isISOControl() }) return null
        val uri = try { URI(text) } catch (e: URISyntaxException) { return null }
        val scheme = uri.scheme?.lowercase(Locale.ROOT)
        if (scheme != "http" && scheme != "https") return null
        val host = uri.host?.lowercase(Locale.ROOT)?.removePrefix("www.")?.takeIf { it.isNotEmpty() } ?: return null
        if (uri.rawUserInfo != null) return null
        val names = uri.rawQuery.orEmpty().split('&').map { it.substringBefore('=').lowercase(Locale.ROOT) }
        if (names.any { n -> SECRET_PARAMS.any { it in n } }) return null
        // A fragment is where a single-page app keeps tokens; the page does not need it.
        val noFragment = text.substringBefore('#')
        return noFragment to host
    }

    /** The title from the page's JSON-LD (`name`, else `headline`), short and on one line; null when there is none. */
    fun title(structuredData: String?): String? {
        val json = structuredData?.takeIf { it.isNotBlank() } ?: return null
        val o = try { JSONObject(json) } catch (e: org.json.JSONException) { return null }
        val raw = o.optString("name").ifBlank { o.optString("headline") }
        val line = raw.lines().firstOrNull().orEmpty().trim()
        return line.takeIf { it.isNotEmpty() }?.take(MAX_TITLE)
    }

    /** Builds the context from what the system handed over, or null when this screen gives HQ nothing it may use. */
    fun from(pkg: String?, own: String, webUri: String?, structuredData: String?, now: Long): ScreenContext? {
        if (denied(pkg, own)) return null
        val (address, host) = cleanAddress(webUri) ?: return null
        return ScreenContext(address, host, title(structuredData), now)
    }

    /**
     * The question as it is sent: the owner's words, then one visible line. HQ may fetch the address; the owner reads the same line in the chat.
     * [textWithheld] leaves out the line saying screen text went along, because it looked like a money message.
     */
    fun withReference(question: String, ctx: ScreenContext?, textApp: String? = null, textWithheld: Boolean = false): String {
        val lines = listOfNotNull(
            ctx?.let { "(on my screen: ${it.address})" },
            if (textWithheld) null else textApp?.let(ScreenTextRules::reference),
        )
        return if (lines.isEmpty()) question else question + "\n\n" + lines.joinToString("\n")
    }
}

/** The context of the latest Home hold, in memory only (the address, and the page's text the owner may choose to share). Each press clears the last one, so an old page can never ride along on a new question. */
object ScreenContexts {
    private const val FRESH_MS = 10 * 60_000L
    /** A page's words are not kept as long as its address: a sheet left open this long asks again from a fresh press. */
    private const val TEXT_FRESH_MS = 3 * 60_000L

    @Volatile private var current: ScreenContext? = null
    @Volatile private var text: ScreenText? = null
    @Volatile private var picture: ScreenPicture? = null

    /** Android did not offer the screen to this press (the owner's "use text from screen" switch is off, or the phone has none). */
    @Volatile var systemOff: Boolean = false
        private set

    fun begin(off: Boolean) {
        current = null
        text = null
        picture = null
        systemOff = off
    }

    fun set(ctx: ScreenContext?) {
        current = ctx
    }

    fun latest(now: Long = System.currentTimeMillis()): ScreenContext? = current?.takeIf { now - it.at in 0..FRESH_MS }

    /** What the app drew, offered to the owner as one tap. Memory only; it is gone when the sheet closes or the next press begins. */
    fun setText(t: ScreenText?) {
        text = t
    }

    fun latestText(now: Long = System.currentTimeMillis()): ScreenText? = text?.takeIf { now - it.at in 0..TEXT_FRESH_MS }

    fun clearText() {
        text = null
    }

    /** A picture of the screen this press, memory only, kept as long as the page's words. */
    fun setPicture(p: ScreenPicture?) {
        picture = p
    }

    fun latestPicture(now: Long = System.currentTimeMillis()): ScreenPicture? = picture?.takeIf { now - it.at in 0..TEXT_FRESH_MS }

    fun clearPicture() {
        picture = null
    }

    /** Reads an assist callback's pieces without keeping any of them. */
    fun read(context: Context, component: ComponentName?, webUri: Uri?, structuredData: String?): ScreenContext? =
        ScreenContextRules.from(component?.packageName, context.packageName, webUri?.toString(), structuredData, System.currentTimeMillis())
}

/** The one-line nudge to turn the Android switch on: shown at most [LIMIT] times, so it never nags. */
object ScreenHint {
    private const val PREFS = "voice"
    private const val KEY = "screen_hint_shown"
    const val LIMIT = 3

    fun due(c: Context): Boolean = c.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getInt(KEY, 0) < LIMIT

    fun markShown(c: Context) {
        val p = c.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        p.edit().putInt(KEY, p.getInt(KEY, 0) + 1).apply()
    }
}
