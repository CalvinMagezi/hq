package example.hq.spike.ui.settings

import example.hq.spike.data.KnownTool
import example.hq.spike.data.LockboxAccess
import example.hq.spike.data.LockboxCaller
import example.hq.spike.data.LockboxChosen
import example.hq.spike.data.LockboxItem
import example.hq.spike.data.LockboxPermission
import example.hq.spike.data.LockboxState
import example.hq.spike.data.LockboxWho
import java.time.Duration
import java.time.Instant
import java.time.ZoneId

/**
 * Who may go how far with what in the Lockbox, worked out from what HQ answered. HQ itself decides; this only says it on
 * the screen (docs/security/LOCKBOX.md, "Levels"). The web's `lockboxLevels.ts` is the same. A level of null means the
 * owner said nothing and the first use asks them.
 */
internal object LockboxLevels {
    /** The levels a caller can have with an item. A plain key has no Save: HQ cannot tell what a change made with one does. */
    fun choices(caller: LockboxCaller, key: Boolean): List<LockboxAccess> =
        LockboxAccess.entries.filter { it <= caller.max && !(key && it == LockboxAccess.Save) }

    private fun unsaid(caller: LockboxCaller): LockboxAccess? = if (caller.asks) null else LockboxAccess.Off

    fun of(box: LockboxState, caller: LockboxCaller, item: String, now: Instant): LockboxAccess? =
        current(box, caller, item, now)?.access ?: unsaid(caller)

    /** The permission that counts now, when it is one that ends. */
    fun ending(box: LockboxState, caller: LockboxCaller, item: String, now: Instant): LockboxPermission? = current(box, caller, item, now)?.takeIf { it.until != null }

    private fun current(box: LockboxState, caller: LockboxCaller, item: String, now: Instant): LockboxPermission? =
        box.permissions.firstOrNull { it.item == item && it.who == caller.who && (it.until == null || now.epochSecond < it.until) }

    /** How long a level the owner picks lasts. */
    enum class Lasts { Always, Hour, Today, Week }

    /** The same as seconds from now, for HQ to count from its own clock. Today ends at midnight where the owner is. */
    fun seconds(lasts: Lasts, now: Instant, zone: ZoneId = ZoneId.systemDefault()): Long? = when (lasts) {
        Lasts.Always -> null
        Lasts.Hour -> 3600
        Lasts.Week -> 7 * 86_400
        Lasts.Today -> Duration.between(now, now.atZone(zone).toLocalDate().plusDays(1).atStartOfDay(zone).toInstant()).seconds.coerceAtLeast(60)
    }

    /**
     * What is left when a level with an end is over: the lasting one below it if there was one, else what holds when the
     * owner said nothing. HQ keeps nothing that goes as far as the level that ends.
     */
    fun afterEnd(box: LockboxState, caller: LockboxCaller, item: String, picked: LockboxAccess, now: Instant): LockboxAccess? {
        val ending = ending(box, caller, item, now)
        val lasting = if (ending != null) ending.then else current(box, caller, item, now)?.access
        return if (lasting != null && lasting < picked) lasting else unsaid(caller)
    }

    private fun uses(level: LockboxAccess?) = level != null && level != LockboxAccess.Off

    /** Those who may use an item with no further question. */
    fun users(box: LockboxState, item: String, now: Instant): List<LockboxCaller> = box.callers.filter { uses(of(box, it, item, now)) }

    fun tools(box: LockboxState): List<LockboxItem> = box.items.filterNot { it.login }

    fun count(box: LockboxState, caller: LockboxCaller, now: Instant): Int = tools(box).count { uses(of(box, caller, it.name, now)) }

    // HQ and the owner need no permission.
    private val NOT_LISTED = setOf("hq", "owner")

    /** Permissions for somebody with no line of their own: a device, one kind of helper, an app that is gone. */
    fun others(box: LockboxState): List<LockboxPermission> = box.permissions.filter { p -> box.callers.none { it.who == p.who } && p.who.kind !in NOT_LISTED }

    /**
     * Where the sheet that connects a tool starts: apps the owner connected may look, the rest are off. For a plain key
     * nothing is said. One the owner shut out of everything stays off.
     */
    fun start(caller: LockboxCaller, key: Boolean): LockboxAccess? = when {
        caller.shutOut -> LockboxAccess.Off
        key -> unsaid(caller)
        caller.kind == LockboxCaller.Kind.Connection -> LockboxAccess.Look
        else -> LockboxAccess.Off
    }

    /** What to send for the picks: one the owner left unsaid stays unsaid. */
    fun chosen(callers: List<LockboxCaller>, picks: Map<LockboxWho, LockboxAccess>, key: Boolean): List<LockboxChosen> =
        callers.mapNotNull { c -> (picks[c.who] ?: start(c, key))?.let { LockboxChosen(c.who, it) } }

    private val COMPANIES = listOf(
        Regex("claude|anthropic", RegexOption.IGNORE_CASE) to "Anthropic",
        Regex("chatgpt|openai|codex", RegexOption.IGNORE_CASE) to "OpenAI",
        Regex("gemini|google", RegexOption.IGNORE_CASE) to "Google",
    )

    /** Who gets to read what an app reads, by the name it is connected under. */
    fun company(name: String): String? = COMPANIES.firstOrNull { it.first.containsMatchIn(name) }?.second

    private fun host(address: String): String = address.removePrefix("https://").split('/', ':').first()

    /** The tools HQ knows the address of that are not connected yet. */
    fun toConnect(box: LockboxState): List<KnownTool> =
        box.knownTools.filter { k -> box.items.none { i -> i.signIn && i.sites.any { host(it) == host(k.url) } } }

    /** A tool the owner has a password for and could connect instead. */
    fun instead(box: LockboxState): KnownTool? =
        toConnect(box).firstOrNull { k -> box.items.any { i -> i.login && i.sites.any { k.label.lowercase() in host(it).split('.') } } }

    /** A sign-in under way at a tool: what was there before, and the name of the one being renewed, empty for a new one. */
    data class UnderWay(val before: List<LockboxItem>, val again: String)

    /**
     * The sign-in the owner just finished: a new one, or the renewed one if it changed. Another one can change
     * meanwhile (HQ renews them by itself), and that is not it.
     */
    fun finished(underWay: UnderWay, now: List<LockboxItem>): String? {
        val before = underWay.before.associateBy { it.name }
        return now.firstOrNull { i ->
            val was = before[i.name]
            i.signIn && if (underWay.again.isEmpty()) was == null else i.name == underWay.again && i.updatedAt > (was?.updatedAt ?: 0)
        }?.name
    }
}
