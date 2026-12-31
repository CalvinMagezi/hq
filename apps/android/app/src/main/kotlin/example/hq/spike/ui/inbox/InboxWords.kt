package example.hq.spike.ui.inbox

import example.hq.spike.ui.shell.PhoneClock
import example.hq.spike.data.HqClient
import example.hq.spike.data.HqClient.InboxItem
import example.hq.spike.ui.chat.blocks.Plain
import example.hq.spike.ui.helpers.AskKind
import example.hq.spike.ui.helpers.HelperWords
import java.time.Duration
import java.time.Instant
import java.time.OffsetDateTime
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.DateTimeParseException

/** [DeskCap] and [PausedHelper] are a helper HQ stopped on a limit: answered with their own two words, never Allow or Not now. */
enum class CardKind { HelperAsks, TaskReview, Approval, SandboxGrant, HelperStuck, Update, SignIn, Reminder, Ask, DeskCap, PausedHelper }

enum class CardIcon { Sparkle, Info, Pause, Check, Task, Warning }

/** An inbox row in the owner's words. [sessionId] is set for a helper at a prompt, which is answered by typing keys into it first. */
data class InboxCard(
    val id: String,
    val kind: CardKind,
    val title: String,
    val body: String,
    val where: String,
    val createdAt: String,
    val icon: CardIcon,
    val sessionId: String?,
    val canAllow: Boolean,
    val allowLabel: String,
    val link: String?,
    val asked: String,
    val state: String,
    /** For a task waiting to be checked: its short id (such as FR-12), to open it in Tasks. */
    val taskRef: String? = null,
    /** For a helper at a prompt: the lines the notice quoted from its screen. An answer is sent only if the helper's screen still shows this dialog. */
    val excerpt: List<String> = emptyList(),
    /** For an approval: everything it says. The card shows [body], cut short; the details page shows this, and answers from there. */
    val fullBody: String = "",
    /** For a helper's question the server read: the dialog the answer goes to. Answered through the server, never by keys typed here. */
    val dialog: HqClient.AlertDialog? = null,
    /** HQ's own word that allowing this takes something away, and the one verb for it. The card's words never decide this. */
    val loses: Boolean = false,
    val verb: String? = null,
    /** Why this card must be opened before it can be allowed (`long_request` or `outside_text`), HQ's word; null when it can be allowed as it stands. */
    val readFirst: String? = null,
    /** For an approval: the tool and its arguments, exactly as HQ sent them. */
    val tool: String? = null,
    val toolArgs: String? = null,
    /** The whole site a fetch request can be allowed for. */
    val site: String? = null,
    /** The kind of command on a computer this chat can be allowed to run there without asking ("git commit"). */
    val pattern: String? = null,
    /** For an approval from a voice turn: what the owner said, taken off the front of the description. */
    val quote: String? = null,
    /** The chat an approval came from, so Keep going can answer in it. */
    val threadId: String? = null,
    /** For a new sign-in: the device that signed in, and its name when HQ's device list has it. */
    val signInDevice: String? = null,
    val deviceLabel: String? = null,
    /** Its topic is silenced: it waits in the list without counting on the badge. */
    val silenced: Boolean = false,
    /** The request laid out to be read: an email as an email, anything else value by value. */
    val request: example.hq.spike.data.RequestView? = null,
    /** What became of a connection's request once answered. */
    val outcome: String? = null,
    /** HQ's word on where the Inbox shows it: see [InboxSections]. */
    val section: String? = null,
    /** From HQ's `source_group`: `you`, `helpers` or `system`. Null from an HQ that does not say, which keeps the list as it was. */
    val group: String? = null,
    /** HQ's word that only the owner can decide it. Null when HQ does not say. */
    val ownerOnly: Boolean? = null,
    /** Why HQ moved it out of Needs you by itself; set only on tidied items, which Done lists as "No longer waiting". */
    val expiredReason: String? = null,
    /** How many times this site was already allowed in a chat; the "Allow all for this site" offer needs [SITE_ASKS_BEFORE_OFFER]. */
    val siteApprovals: Int? = null,
    /** The day's summary of helper finishes, which the Updates tab shows as one expandable row. */
    val digest: Boolean = false,
    /** A Later offer's row: it can bring the offer back to its chat. Null on every other row. [openLabel] is HQ's word for the button. */
    val openLabel: String? = null,
    /** Ids of updates folded into this one as the same event: clearing the row clears them too. */
    val alsoIds: List<String> = emptyList(),
    /** Parsed details of a sandbox-grants access request, shown on its Inbox card and details page. */
    val sandboxGrant: ParsedSandboxGrant? = null,
    /** For an approval to send something: the message itself, whose first two lines the card quotes in place of the tool call. */
    val sends: MessageQuote? = null,
    /** For an update: whether the owner has seen it. Null when HQ does not say. */
    val read: Boolean? = null,
    /** HQ's `source_task`: what wrote the row. The Updates chips sort by it. */
    val sourceTask: String? = null,
    /** HQ read a helper's question in it, so the Helpers chip counts it. */
    val fromHelper: Boolean = false,
    /** A vault file this item hands over, as a path from the vault root. Opened through [InboxActions.onOpenFile]. */
    val file: String? = null,
    /** For an approval: the facts HQ read from the call it binds (computer, folder, command), shown whole so the card can be answered. */
    val summary: List<HqClient.SummaryRow> = emptyList(),
    /** For an approval that offers "always allow this here": where the push goes (`<owner>/<repo>:<branch>`). Null when HQ offers none. */
    val rule: String? = null,
    /** For an approval: the chat had read outside text when it asked, which the card says beside Allow. */
    val tainted: Boolean = false,
    /** What HQ says each place may offer for this approval; null from an older HQ. When set it decides the buttons everywhere. */
    val reach: example.hq.spike.data.ReachFacts? = null,
    /** The web chat this notification belongs to (`chat`), or null when it does not belong to one chat. */
    val chat: String? = null,
    /** The topic whose own chat raised it, which the card names; null for the main chat. */
    val topic: example.hq.spike.data.TopicRef? = null,
    /** True when the server included the top-level `chat` field (false on older servers). */
    val hasChat: Boolean = false,
    /** HQ's label and risk tier for this ask; notices word themselves from it when HQ sends it. */
    val notice: example.hq.spike.data.NoticeFacts? = null,
    /** For a structured question HQ asked (`ask_owner`): its questions and options. Such a card is never answered with Allow. */
    val ask: example.hq.spike.data.AskFacts? = null,
    /** Work is held until this is answered, so it raises the tray. */
    val blocks: Boolean = false,
) {
    /** The file's name, for the button. */
    val fileName: String? get() = file?.substringAfterLast('/')?.ifBlank { null }

    val ids: List<String> get() = listOf(id) + alsoIds

    /** The whole-site offer: with no count from HQ (an older one) as before; with a count, only from the third ask. */
    val offersWholeSite: Boolean get() = site != null && (siteApprovals == null || siteApprovals >= SITE_ASKS_BEFORE_OFFER)

    /** A request from a helper the owner's agents are handling: it never takes the hero place and never counts on the badge. */
    val fromHelpers: Boolean get() = group == GROUP_HELPERS && ownerOnly == false
}

const val GROUP_HELPERS = "helpers"

/** The third ask: the whole-site offer shows from the third approval of one site, so after two. */
const val SITE_ASKS_BEFORE_OFFER = 2

/** Turns what the server stores into the plain titles, bodies and buttons of the Inbox board. */
object InboxWords {
    /** What stands before a decided item's title. A request was declined; a task, a reminder or a helper's news was only put off. */
    fun decidedWord(kind: CardKind, approved: Boolean): String = when {
        approved -> "Allowed: "
        kind in REQUESTS -> "Declined: "
        else -> "Not now: "
    }

    private val REQUESTS = setOf(CardKind.Approval, CardKind.HelperAsks, CardKind.SandboxGrant)

    /**
     * The line shown once a question is answered: the server's own words when it would not do what was chosen, the plain "could not
     * send" line when the sentence for the chat went nowhere, and otherwise the receipt of the answer.
     */
    fun askAnswered(sent: example.hq.spike.data.AskLine.Sent, refused: String?, receipt: String, notSent: String): String = when {
        sent == example.hq.spike.data.AskLine.Sent.Refused && refused != null -> refused
        sent == example.hq.spike.data.AskLine.Sent.NotSent -> notSent
        else -> receipt
    }

    /** The answer that approves this call and makes the rule the card offered; the same word the web card sends. */
    const val ALLOW_RULE_ACTION = "approve_rule"

    /**
     * The destination to put on "Always allow pushing ..." when this card may offer it, else null. Only an approval HQ itself marked
     * with a rule offer shows it, and only where the card can be answered at all (the same places Allow shows); never on a reminder,
     * sign-in or sandbox grant.
     */
    fun ruleDestination(card: InboxCard, onDetailsPage: Boolean = false): String? =
        card.rule?.takeIf { card.kind == CardKind.Approval && card.dialog == null && (card.canAllow || onDetailsPage) }

    private val HELPER_TITLE = Regex("^(?:Helper|Harness session) '(.*)' (is waiting for you|needs an answer|keeps showing a prompt)$")
    private val SESSION = Regex("Session (\\S+) on (\\S+) is (?:blocked on a prompt or approval|waiting at a prompt)")
    /** The source of a task that is ready to check; the Tasks chip counts it. */
    const val TASK_REVIEW_SOURCE = "task_ready_for_review"
    private val TASK_PREFIX = Regex("^[A-Za-z][A-Za-z0-9]*(?:-[A-Za-z0-9]+)*-\\d+:\\s+")
    private const val MAX_BODY = 160
    private const val APPROVAL_BODY = 400

    private const val DIGEST_SOURCE = "fleet-digest"

    /** The source of the line that says text was sent from another device (`send_to_devices` in HQ). */
    const val SENT_SOURCE = "sent_to_devices"

    /** The source of a reminder's ping (`REMINDER_SOURCE` in HQ): the owner set it for this time, so it is something to do, not news. */
    const val REMINDER_SOURCE = "reminder"
    private val RUN_TITLE = Regex("^HQ wants to run (\\S+)$")

    /** What holds work up, for an HQ that does not say so itself. */
    private val OLDER_BLOCKING = setOf(CardKind.SignIn, CardKind.Ask, CardKind.HelperAsks, CardKind.SandboxGrant, CardKind.Approval, CardKind.DeskCap, CardKind.PausedHelper)

    fun card(item: InboxItem): InboxCard = worded(item).let { c ->
        c.copy(
            title = plainTitle(c.title), silenced = item.silenced, group = item.sourceGroup, ownerOnly = item.ownerOnly,
            expiredReason = item.expiredReason, siteApprovals = item.siteApprovals, digest = item.sourceTask == DIGEST_SOURCE,
            openLabel = bringBackLabel(item), read = item.read, sourceTask = item.sourceTask, fromHelper = item.dialog != null, file = item.file,
            chat = item.chat, topic = item.chatTopic, hasChat = item.hasChat, notice = item.notice, ask = item.ask,
            blocks = item.waiting?.blocks ?: (c.kind in OLDER_BLOCKING),
            section = item.section,
        )
    }

    /** The button of a row that can bring an offer back: HQ's word, or "" when it sends none (the screen then says "Bring it back"). Null when the row has no `open` action. */
    fun bringBackLabel(item: InboxItem): String? = if ("open" in item.actions && item.state == "pending") item.openLabel?.trim().orEmpty() else null

    /** What HQ wants to do, in a sentence, for a tool name. A name this does not know gets the generic line, never the snake_case name. */
    fun toolSentence(tool: String): String = when (tool.trim()) {
        "calendar_delete_event" -> "HQ wants to delete a calendar event"
        "calendar_create_event" -> "HQ wants to add a calendar event"
        "calendar_update_event" -> "HQ wants to change a calendar event"
        "calendar_list_events" -> "HQ wants to look at your calendar"
        "contacts_search" -> "HQ wants to look up a contact"
        "finance_import_messages" -> "HQ wants to read your mobile-money messages"
        "bash" -> "HQ wants to run a command"
        "web_fetch" -> "HQ wants to open a web page"
        "task_delete" -> "HQ wants to delete a task"
        "harness_session_spawn" -> "HQ wants to start a helper"
        else -> "HQ wants to use a tool"
    }

    /** "HQ wants to run calendar_delete_event" becomes a sentence; any other title is left alone. */
    fun plainTitle(title: String): String = RUN_TITLE.matchEntire(title.trim())?.let { toolSentence(it.groupValues[1]) } ?: title

    private fun worded(item: InboxItem): InboxCard {
        val helper = HELPER_TITLE.matchEntire(item.title.trim())
        val session = SESSION.find(item.description)
        return when {
            // A new sign-in is answered It was me or Sign it out, never Allow: its words come from the catalogue on screen.
            item.signInDevice != null -> InboxCard(item.id, CardKind.SignIn, Plain.strip(item.title.trim()), "", "", item.createdAt, CardIcon.Info, null, false, "", item.link, askedBy(item, null), item.state, signInDevice = item.signInDevice)
            item.kind == "action_needed" && item.sourceTask == example.hq.spike.data.SANDBOX_GRANTS_SOURCE -> {
                val parsed = SandboxGrantWords.parse(item)
                val title = Plain.strip(item.title.trim())
                InboxCard(
                    item.id, CardKind.SandboxGrant, title, parsed.resource, whereOf(item, null), item.createdAt, CardIcon.Info,
                    parsed.sessionId, canAllow = true, allowLabel = "Allow", link = item.link, asked = askedBy(item, null),
                    state = item.state, sandboxGrant = parsed,
                )
            }
            // HQ's own question: answered on its card with a pick or the owner's words, never with Allow.
            item.ask != null -> InboxCard(
                item.id, CardKind.Ask, Plain.strip(item.ask.title.ifBlank { item.title }.trim()), Plain.strip(item.ask.context.orEmpty().ifBlank { item.description }.trim()),
                whereOf(item, null), item.createdAt, CardIcon.Sparkle, null, false, "", item.link, askedBy(item, null), item.state,
            )
            // A reminder the owner set rang: Done and Snooze answer it, and it is never "News".
            item.sourceTask == REMINDER_SOURCE -> InboxCard(
                item.id, CardKind.Reminder, Plain.strip(item.title.trim()), Plain.strip(item.description.trim()), "Reminder", item.createdAt, CardIcon.Info,
                null, false, "", item.link, "Reminder", item.state,
            )
            // A desk at its spend cap, or a helper HQ paused: a plain "no" to these would stop the helper, so each has its own buttons.
            RAISE_CAP in item.actions -> stopped(item, CardKind.DeskCap, "Raise the cap")
            RESUME_HELPER in item.actions -> stopped(item, CardKind.PausedHelper, "Resume")
            helper != null -> helperCard(item, helper.groupValues[1], helper.groupValues[2], session?.groupValues?.get(1), session?.groupValues?.get(2))
            // HQ says this is a helper's prompt it read, whatever its title says.
            item.waiting?.kind == example.hq.spike.data.WaitingFacts.HELPER_PROMPT && item.dialog != null ->
                dialogCard(item, "A helper", item.dialog, session?.groupValues?.get(2))
            item.kind == "action_needed" && item.sourceTask == TASK_REVIEW_SOURCE -> {
                // Saying yes here only clears the notice, so it is not offered as "Allow": the owner is asked to look at the task.
                val body = Plain.strip(item.description.trim()).let { if (it.length > APPROVAL_BODY) it.take(APPROVAL_BODY).trimEnd() + "…" else it }
                InboxCard(item.id, CardKind.TaskReview, Plain.strip(item.title.trim()).replace(TASK_PREFIX, ""), body, "Task ready to check", item.createdAt, CardIcon.Task, null, false, "Check it", item.link, askedBy(item, null), item.state, taskRef = TASK_PREFIX.find(item.title.trim())?.value?.trim()?.removeSuffix(":"))
            }
            item.actions.any { it == "approve" || it == "reject" } -> {
                val (quote, rest) = splitQuote(item.description)
                val full = Plain.strip((item.approval?.words ?: rest).trim())
                val body = if (full.length > APPROVAL_BODY) full.take(APPROVAL_BODY).trimEnd() + "…" else full
                val summary = item.approval?.summary.orEmpty()
                // Answered from the card only when the card shows what is decided in full: HQ's summary of the call, or a body short enough
                // to read whole when HQ also reported taint status. A card with no summary and no taint info must open details first.
                val taintedOpt = item.approval?.tainted
                val tainted = taintedOpt == true
                val hasSummary = summary.isNotEmpty()
                val hasTaintInfo = taintedOpt != null
                // HQ now decides this once for web and phone (`read_first`); an older HQ keeps the rule the card had.
                val ruled = item.approval?.ruled == true
                // HQ's one word on the closed card; the rules under it are for an HQ that does not say.
                val inline = item.waiting?.quick ?: if (item.reach != null) {
                    item.reach.at(example.hq.spike.data.ReachFacts.APP) == example.hq.spike.data.ReachFacts.ALLOW
                } else if (ruled) {
                    item.approval?.readFirst == null
                } else {
                    (hasSummary || hasTaintInfo) && (
                        (hasSummary && !(tainted && item.approval?.loses == true)) ||
                            (hasTaintInfo && !tainted && full.length <= APPROVAL_BODY)
                        )
                }
                // A closed card that leaves part of the request out never allows it.
                val whole = item.request?.let { !RequestText.isCut(it) } ?: true
                InboxCard(item.id, CardKind.Approval, Plain.strip(item.title.trim()), body, item.request?.who ?: whereOf(item, null), item.createdAt, CardIcon.Info, null, inline && whole, "Allow", item.link, item.request?.who ?: askedBy(item, null), item.state, fullBody = full, request = item.request, loses = item.approval?.loses == true, verb = item.approval?.verb, readFirst = item.approval?.readFirst, tool = item.approval?.tool?.ifBlank { null }, toolArgs = item.approval?.args?.ifBlank { null }, site = item.approval?.site, pattern = item.approval?.pattern, quote = quote, threadId = item.approval?.threadId, sends = item.waiting?.let { w -> w.quoteLines.takeIf { it.isNotEmpty() }?.let { MessageQuote(w.quoteTo, it, w.quoteMore) } }, summary = summary, rule = item.approval?.rule, tainted = tainted, reach = item.reach)
            }
            else -> InboxCard(item.id, CardKind.Update, Plain.strip(item.title.trim()), item.outcome ?: Plain.strip(item.description.trim()), whereOf(item, null), item.createdAt, updateIcon(item), null, false, "", item.link, item.request?.who ?: askedBy(item, null), item.state, fullBody = item.outcome?.let { Plain.strip(item.description.trim()) }.orEmpty(), request = item.request, outcome = item.outcome)
        }
    }

    private const val RAISE_CAP = "raise_cap"
    private const val STOP_DESK = "stop_desk"
    private const val RESUME_HELPER = "resume_helper"
    private const val STOP_HELPER = "stop_helper"

    private fun stopped(item: InboxItem, kind: CardKind, yes: String): InboxCard {
        val full = Plain.strip(item.description.trim())
        val body = if (full.length > APPROVAL_BODY) full.take(APPROVAL_BODY).trimEnd() + "…" else full
        return InboxCard(item.id, kind, Plain.strip(item.title.trim()), body, "A helper", item.createdAt, CardIcon.Pause, null, false, yes, item.link, "A helper", item.state, fullBody = full)
    }

    /** What HQ is sent for a yes or no on [kind]'s own buttons. */
    fun actionFor(kind: CardKind, allow: Boolean): String = when (kind) {
        CardKind.DeskCap -> if (allow) RAISE_CAP else STOP_DESK
        CardKind.PausedHelper -> if (allow) RESUME_HELPER else STOP_HELPER
        else -> if (allow) "approve" else "reject"
    }

    private fun helperCard(item: InboxItem, label: String, what: String, sessionId: String?, host: String?): InboxCard {
        val who = label.trim().split(' ', '(').firstOrNull { it.isNotBlank() }?.replaceFirstChar { it.uppercase() } ?: "A helper"
        val line = lastLine(item.description)
        val dialog = item.dialog?.takeIf { !it.answered }
        if (what == "is waiting for you" && dialog != null) return dialogCard(item, who, dialog, host)
        return when (what) {
            "is waiting for you" -> {
                val excerpt = HelperWords.excerptLines(item.description)
                val ask = HelperWords.blocked(excerpt)
                // Answered from the card only when the card shows everything the owner needs to decide, and Enter would take a plain
                // yes once (the tap checks the same again on the live screen); otherwise the helper's own page does.
                val inline = sessionId != null && ask != null && HelperWords.canAnswerInline(ask) && HelperWords.enterMeansOnce(excerpt)
                val body = when {
                    ask == null -> if (line.isNotEmpty()) "It stopped to ask: $line" else "It stopped to ask before going on."
                    ask.kind == AskKind.Other -> "It stopped to ask: ${ask.question}"
                    else -> HelperWords.askText(ask)
                }
                InboxCard(
                    item.id, CardKind.HelperAsks, "$who needs your OK", body, whereOf(item, host), item.createdAt, CardIcon.Sparkle, sessionId, inline,
                    if (inline) "Allow once" else "Open helper", item.link, askedBy(item, host), item.state, excerpt = excerpt,
                )
            }
            "keeps showing a prompt" -> InboxCard(
                item.id, CardKind.HelperStuck, "A helper is stuck", "$who keeps hitting the same question, so HQ stopped answering it.",
                whereOf(item, host), item.createdAt, CardIcon.Pause, sessionId, false, "Take a look", item.link, askedBy(item, host), item.state,
            )
            else -> InboxCard(
                item.id, CardKind.HelperStuck, "$who needs an answer", "It is waiting in its chat.",
                whereOf(item, host), item.createdAt, CardIcon.Pause, sessionId, false, "Take a look", item.link, askedBy(item, host), item.state,
            )
        }
    }

    /**
     * A helper's question the server read: the card says what it asks and the command or path it is about, and offers Allow
     * once only when the server named a plain yes-once answer. The answer goes to the server, which sends it to that dialog
     * and no other, so nothing here reads the screen.
     */
    private fun dialogCard(item: InboxItem, who: String, d: HqClient.AlertDialog, host: String?): InboxCard {
        val body = listOfNotNull(d.question, d.command).joinToString("\n").ifBlank { "It stopped to ask before going on." }
        val canAllow = d.approveLabel != null
        return InboxCard(
            item.id, CardKind.HelperAsks, "$who needs your OK", body, whereOf(item, host), item.createdAt, CardIcon.Sparkle, d.sessionId, canAllow,
            if (canAllow) "Allow once" else "Open helper", item.link, askedBy(item, host), item.state, dialog = d, loses = d.loses, verb = d.verb,
        )
    }

    /** What the helper is asking, from the screen excerpt the supervisor includes. */
    private val SAID = Regex("^You said: “(.*?)”\\n\\n", RegexOption.DOT_MATCHES_ALL)

    /** An approval from a voice turn starts with the question the owner spoke; it is shown as a quote and left out of the body. */
    internal fun splitQuote(description: String): Pair<String?, String> {
        val m = SAID.find(description.trimStart()) ?: return null to description
        return m.groupValues[1].trim().ifBlank { null } to description.trimStart().removeRange(m.range)
    }

    internal fun lastLine(description: String): String {
        val lines = description.lines().map { it.trim() }.filter { it.isNotEmpty() }
        val readIt = lines.indexOfFirst { it.startsWith("Read it with") }
        val before = if (readIt >= 0) lines.take(readIt) else lines
        // A quoted screen is the helper's words; the lines that mark where it starts and ends are not.
        val quoted = HelperWords.excerptLines(description).map { it.trim() }.filter { it.isNotEmpty() }
        val said = quoted.ifEmpty { before.drop(1).filter { it != HelperWords.OUTPUT_OPEN && it != HelperWords.OUTPUT_CLOSE } }
        val candidates = said.filter { !it.startsWith("<") && !it.startsWith("```") && it.any(Char::isLetter) }
        // The question, not the choices under it: the last line that asks something, else the last line.
        val line = (candidates.lastOrNull { it.endsWith("?") } ?: candidates.lastOrNull()).orEmpty()
        return if (line.length > MAX_BODY) line.take(MAX_BODY).trimEnd() + "…" else line
    }

    private fun whereOf(item: InboxItem, host: String?): String = host ?: when (val s = item.sourceTask) {
        // HQ's own approvals: the source's name says nothing to a person.
        null, "", "owner-approval" -> "HQ"
        "session-supervisor", "session_chat", example.hq.spike.data.SANDBOX_GRANTS_SOURCE -> "A helper"
        else -> s.replace('-', ' ').replace('_', ' ').replaceFirstChar { it.uppercase() }
    }

    private fun askedBy(item: InboxItem, host: String?): String = whereOf(item, host)

    private fun updateIcon(item: InboxItem): CardIcon {
        val t = item.title.lowercase()
        return when {
            listOf("finished", "done", "saved", "complete").any { it in t } -> CardIcon.Check
            listOf("ready to check", "task").any { it in t } -> CardIcon.Task
            listOf("low", "failed", "error", "stuck", "offline", "full").any { it in t } -> CardIcon.Warning
            else -> CardIcon.Info
        }
    }

    private fun parse(value: String): Instant? = example.hq.spike.data.Instants.parse(value)

    /** "now", "2 min ago", "1 hour ago", "3 days ago": the age in a card's meta line. */
    fun ago(createdAt: String, now: Instant = Instant.now()): String {
        val then = parse(createdAt) ?: return ""
        val minutes = Duration.between(then, now).toMinutes().coerceAtLeast(0)
        return when {
            minutes < 1 -> "now"
            minutes < 60 -> "$minutes min ago"
            minutes < 120 -> "1 hour ago"
            minutes < 24 * 60 -> "${minutes / 60} hours ago"
            minutes < 48 * 60 -> "yesterday"
            else -> "${minutes / (24 * 60)} days ago"
        }
    }

    private val CLEARED_BY_HQ = Regex("^hq_cleared:[a-z_]+: (.+)$", RegexOption.DOT_MATCHES_ALL)

    /** HQ's own words for why it cleared a request (`hq_cleared:<rule>: <note>`); null when the tidy or the owner moved it. */
    fun clearedNote(reason: String?): String? = reason?.let { CLEARED_BY_HQ.matchEntire(it)?.groupValues?.get(1)?.trim() }

    /** 14:02, in the phone's own time zone, for the end of an update row. */
    fun clock(createdAt: String, zone: ZoneId = ZoneId.systemDefault()): String =
        parse(createdAt)?.atZone(zone)?.toLocalTime()?.let(PhoneClock::time).orEmpty()

    /** "Today", "Yesterday", or "Mon 19 Oct": the heading over a day of rows. */
    fun dayLabel(createdAt: String, now: Instant = Instant.now(), zone: ZoneId = ZoneId.systemDefault()): String {
        val day = parse(createdAt)?.atZone(zone)?.toLocalDate() ?: return "Earlier"
        val today = now.atZone(zone).toLocalDate()
        return when (day) {
            today -> "Today"
            today.minusDays(1) -> "Yesterday"
            else -> day.format(DateTimeFormatter.ofPattern("EEE d MMM", java.util.Locale.getDefault()))
        }
    }

    fun sameDay(createdAt: String, now: Instant = Instant.now(), zone: ZoneId = ZoneId.systemDefault()): Boolean =
        parse(createdAt)?.atZone(zone)?.toLocalDate() == now.atZone(zone).toLocalDate()
}
