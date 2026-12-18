package example.hq.spike.notifs

/**
 * What the phone holds about one notification so the HQ home screen can draw a dot or a row. It lives in memory on this phone
 * and goes nowhere else (docs/security/PHONE_CONTROL.md). [title] and [text] are blank while the phone is locked.
 */
data class NotifItem(
    val key: String,
    val pkg: String,
    /** One conversation or thread inside the app, so rows group the way the shade does. Blank when the app gave none. */
    val convo: String,
    val title: String,
    val text: String,
    val whenMs: Long,
    val canReply: Boolean,
)

/** What the listener tells the rules about a notification, as plain values so the rules run without Android. */
data class NotifFacts(
    val pkg: String,
    val ongoing: Boolean,
    val groupSummary: Boolean,
    /** The app marked it secret on the lock screen. */
    val secret: Boolean,
)

/**
 * The rules for what is kept and how long, as pure functions. The deny check itself is `ScreenContextRules.denied`, the one list
 * for banks, wallets, money, password managers, authenticators, system UI and the lock screen; this takes it as a function so a
 * test can pass a fake and the listener cannot forget it.
 */
object NotifCore {
    /** Most rows held. Past this the oldest go, so a chatty app cannot grow memory without end. */
    const val MAX_ITEMS = 200

    /** How long a notification stays held after it arrived, even if the shade still shows it: six hours. */
    const val MAX_AGE_MS = 6 * 60 * 60_000L

    /** Longest title or text kept. The panel shows a line or two; more is never needed. */
    const val MAX_TEXT = 400

    /**
     * Whether a notification may be held at all. A denied app is dropped before anything about it is read, an app the owner
     * muted is dropped, and so are ongoing notices (a timer, a download, a call), group summaries (the rows inside carry the
     * words) and anything the app marked secret.
     */
    fun accept(f: NotifFacts, denied: (String) -> Boolean, muted: Set<String>): Boolean =
        !denied(f.pkg) && f.pkg !in muted && !f.ongoing && !f.groupSummary && !f.secret

    /** Builds the held row. While [locked] the words are blank, so nothing readable sits in memory behind a locked screen. */
    fun item(key: String, facts: NotifFacts, convo: String?, title: CharSequence?, text: CharSequence?, whenMs: Long, canReply: Boolean, locked: Boolean): NotifItem =
        NotifItem(
            key = key,
            pkg = facts.pkg,
            convo = if (locked) "" else clip(convo),
            title = if (locked) "" else clip(title),
            text = if (locked) "" else clip(text),
            whenMs = whenMs,
            canReply = canReply,
        )

    private fun clip(s: CharSequence?): String = s?.toString()?.trim()?.take(MAX_TEXT).orEmpty()

    /** Newest first, grouped by app then conversation, the order the panel reads in. */
    fun order(items: Collection<NotifItem>): List<NotifItem> =
        items.sortedWith(compareBy<NotifItem> { it.pkg }.thenBy { it.convo }.thenByDescending { it.whenMs })

    /** How many are held per app, for the dots. Counts carry no words, so they are fine while the phone is locked. */
    fun counts(items: Collection<NotifItem>): Map<String, Int> = items.groupingBy { it.pkg }.eachCount().toSortedMap()

    /** Drops what is too old and, past [MAX_ITEMS], the oldest. */
    fun prune(items: Map<String, NotifItem>, now: Long): Map<String, NotifItem> {
        val fresh = items.filterValues { now - it.whenMs <= MAX_AGE_MS }
        return if (fresh.size <= MAX_ITEMS) fresh else fresh.entries.sortedByDescending { it.value.whenMs }.take(MAX_ITEMS).associate { it.key to it.value }
    }

    /** The same rows with their words removed, for the moment the phone locks. Counts and reply targets are kept. */
    fun blanked(items: Map<String, NotifItem>): Map<String, NotifItem> =
        items.mapValues { (_, i) -> i.copy(convo = "", title = "", text = "") }
}

/** Why a reply did or did not go, as a code. These are the only words about a reply that are ever written to the audit or sent back. */
enum class ReplyOutcome(val code: String) {
    Sent("sent"),
    /** The notification is gone, or never had a reply box. */
    NoReplyBox("no_reply_box"),
    /** The rung is off, Stop was pressed, or the owner blocked the HQ is acting notice. */
    NotAllowed("not_allowed"),
    /** This request id was already handled, so it did not send twice. */
    Repeat("repeat"),
    /** The app refused the reply, or the listener is not running. */
    Failed("failed"),
    Empty("empty"),
}

/** Request ids already handled, so a retry never sends a reply twice. In memory: a reply to a notification that is gone cannot be sent anyway. */
class ReplyMemory(private val limit: Int = 64) {
    private val seen = LinkedHashSet<String>()

    /** True the first time an id is offered. A blank id is never remembered, so it is refused by the caller instead. */
    @Synchronized
    fun first(requestId: String): Boolean {
        if (requestId.isBlank()) return false
        if (!seen.add(requestId)) return false
        while (seen.size > limit) seen.remove(seen.first())
        return true
    }
}

/** The one step that gets the owner from here to a working listener. */
enum class NotifSetupStep { Done, TurnOnSwitch, OpenAccess }

object NotifSetup {
    /** [switchOn] is HQ's own Small switches rung. [granted] is Android's notification access for this app. */
    fun next(switchOn: Boolean, granted: Boolean): NotifSetupStep = when {
        !switchOn -> NotifSetupStep.TurnOnSwitch
        granted -> NotifSetupStep.Done
        else -> NotifSetupStep.OpenAccess
    }

    /**
     * On Android 13 and newer, an app installed from a file instead of a store is blocked from the notification access screen until
     * the owner allows restricted settings in App info. [installedFromStore] is whether a store installed it.
     */
    fun needsRestrictedHint(sdk: Int, installedFromStore: Boolean): Boolean = sdk >= 33 && !installedFromStore
}
