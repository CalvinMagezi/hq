package example.hq.spike.ui.settings

import example.hq.spike.R
import example.hq.spike.data.LockboxAccess
import example.hq.spike.data.LockboxCaller
import example.hq.spike.data.LockboxChosen
import example.hq.spike.data.LockboxItem
import example.hq.spike.data.LockboxState
import example.hq.spike.data.LockboxUse
import example.hq.spike.data.LockboxWho
import example.hq.spike.data.NewLockboxKey
import example.hq.spike.ui.shell.Words
import java.text.Normalizer
import java.time.Instant

/** How a tool wants its key, in the order the form lists them. [fields] are the names HQ knows the typed lines by. */
enum class LockboxSend(val label: Int, val fields: List<String>) {
    Bearer(R.string.lockbox_send_bearer, listOf("key")),
    Header(R.string.lockbox_send_header, listOf("key")),
    Basic(R.string.lockbox_send_basic, listOf("username", "password")),
    Typed(R.string.lockbox_send_typed, listOf("username", "password")),
}

/** The words and rules of the Lockbox page, tested without a screen. */
object LockboxFacts {
    private const val NAME_MAX = 48
    private const val LOGIN_NAME_MAX = 32

    /** Website logins shown before the owner searches: an import can bring hundreds. */
    const val LOGINS_SHOWN = 8
    private val NOT_NAME = Regex("[^a-z0-9]+")
    private val BETWEEN = Regex("[\\s,]+")

    /** The short name HQ calls a key by, from what the owner calls it: "Notion, work" gives `notion-work`. */
    fun nameFrom(label: String): String =
        Normalizer.normalize(label.lowercase(), Normalizer.Form.NFKD).replace(NOT_NAME, "-").trim('-').take(NAME_MAX).trimEnd('-')

    /** A website login's name is stricter: `my_shop`, starting with a letter. */
    fun nameFrom(label: String, send: LockboxSend): String {
        val name = nameFrom(label)
        if (send != LockboxSend.Typed || name.isEmpty()) return name
        val login = name.replace('-', '_')
        return (if (login[0].isDigit()) "site_$login" else login).take(LOGIN_NAME_MAX).trimEnd('_')
    }

    fun logins(box: LockboxState, find: String): List<LockboxItem> =
        box.items.filter { it.login && "${it.label} ${it.sites.joinToString(" ")} ${it.account}".contains(find.trim(), ignoreCase = true) }

    fun sites(text: String): List<String> = text.split(BETWEEN).filter { it.isNotEmpty() }

    fun may(access: LockboxAccess): Int = when (access) {
        LockboxAccess.Off -> R.string.lockbox_may_off
        LockboxAccess.Look -> R.string.lockbox_may_read
        LockboxAccess.Save -> R.string.lockbox_may_change
        LockboxAccess.Act -> R.string.lockbox_may_act
    }

    /** Google's downloaded file, pasted whole, holds the secret too. */
    fun needsClientSecret(clientId: String): Boolean = clientId.isNotBlank() && !clientId.trimStart().startsWith("{")

    /** What the form sends, or null while something it needs is missing. */
    fun newKey(label: String, sites: String, send: LockboxSend, header: String, values: Map<String, String>, box: LockboxState?, agents: List<LockboxChosen> = emptyList()): NewLockboxKey? {
        val name = nameFrom(label, send)
        val where = sites(sites)
        val typed = send.fields.associateWith { values[it].orEmpty().trim() }
        if (name.isEmpty() || where.isEmpty() || typed.values.any { it.isEmpty() }) return null
        if (send == LockboxSend.Header && header.isBlank()) return null
        val sendAs = if (send == LockboxSend.Header) "header:${header.trim()}" else send.name.lowercase()
        return NewLockboxKey(name, label.trim(), where, sendAs, typed, replace = box?.items.orEmpty().any { it.name == name }, agents = agents)
    }

    /** Who used something, as HQ writes it in the list of uses. */
    fun usedAs(who: LockboxWho): String = if (who.kind == "helpers") "coding helpers" else who.name

    /** When a level that ends does so: the time today, or the day and the time. */
    fun endsAt(w: Words, box: LockboxState, caller: LockboxCaller, item: String, now: Instant): String? {
        val until = LockboxLevels.ending(box, caller, item, now)?.until ?: return null
        val at = Instant.ofEpochSecond(until)
        val day = w.clockOrDay(at, now)
        return if (day == w.clock(at)) day else "$day, ${w.clock(at)}"
    }

    /** "GET api.example.com \u00b7 5 min ago", with "refused" before the time when HQ said no. */
    fun useLine(w: Words, u: LockboxUse, now: Instant): String =
        listOf(u.what, if (u.ok) "" else w.s(R.string.lockbox_refused), AccessWords.ago(w, u.at, now)).filter { it.isNotBlank() }.joinToString(" \u00b7 ")
}
