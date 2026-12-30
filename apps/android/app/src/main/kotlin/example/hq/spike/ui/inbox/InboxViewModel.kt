package example.hq.spike.ui.inbox

import android.app.Application
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import example.hq.spike.NotifAccess
import example.hq.spike.R
import example.hq.spike.data.HqServices
import example.hq.spike.data.InboxCache
import example.hq.spike.data.pollWhileShown
import example.hq.spike.data.readWhenMoved
import example.hq.spike.data.StoredMessage
import example.hq.spike.voice.VoiceTurn
import example.hq.spike.ui.shell.ClientRestore
import example.hq.spike.ui.shell.Undo
import example.hq.spike.ui.shell.UndoKind
import example.hq.spike.ui.shell.UndoResult
import example.hq.spike.data.HqUnavailable
import example.hq.spike.ui.helpers.AnswerCheck
import example.hq.spike.ui.helpers.HelperWords
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.withContext
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import example.hq.spike.data.notifications
import example.hq.spike.data.answerNotification
import example.hq.spike.data.approveLowRisk
import example.hq.spike.data.handoffs
import example.hq.spike.data.fileSafeHandoffs
import example.hq.spike.data.clearDone
import example.hq.spike.data.markAllRead
import example.hq.spike.data.markRead
import example.hq.spike.data.answerDialog
import example.hq.spike.data.answerAsk
import example.hq.spike.data.snoozeAsk
import example.hq.spike.data.sendSessionKeys
import example.hq.spike.data.download
import example.hq.spike.data.helperScreen
import example.hq.spike.data.HqClient
import example.hq.spike.data.KibiinaWaiting
import example.hq.spike.data.PendingSecret
import example.hq.spike.data.SECRET_REQUEST_SOURCE
import example.hq.spike.data.SecretResolution
import example.hq.spike.data.cancelSecret
import example.hq.spike.data.forgetKibiinaWords
import example.hq.spike.data.fulfillSecret
import example.hq.spike.data.kibiinaWaiting
import example.hq.spike.data.kibiinaWords
import example.hq.spike.data.pendingSecrets
import example.hq.spike.ui.secrets.SecretReceipt
import example.hq.spike.data.SandboxGrantProfile
import example.hq.spike.data.sandboxGrantStarters
import example.hq.spike.data.sandboxGrants

/** What the Inbox shows: its first screen ([Needs]), or its history, seen as Updates or as Done. */
enum class InboxTab { Needs, Updates, Done }

/** Where an answer stands on its card: being sent, or failed with a reason shown above the buttons. */
sealed interface Answer {
    data object Sending : Answer
    data class Failed(val reason: String) : Answer
}

/** What the owner decided, or, with [expired], a request HQ stopped waiting on by itself, which can be restored. */
data class DoneEntry(val id: String, val title: String, val createdAt: String, val expired: Boolean = false, /** HQ's own words for why it cleared this, when HQ did. */ val note: String? = null)

data class InboxLine(val text: String, val action: String? = null)

/** The Needs tab's banner while notifications cannot reach the owner: what waited here, and what waits on a server HQ. */
data class InboxBanner(val waited: Int, val server: Int)

data class InboxUi(
    val loaded: Boolean = false,
    val offline: Boolean = false,
    val tab: InboxTab = InboxTab.Needs,
    val needs: List<InboxCard> = emptyList(),
    val updates: List<InboxCard> = emptyList(),
    val done: List<DoneEntry> = emptyList(),
    val answering: Map<String, Answer> = emptyMap(),
    val details: InboxCard? = null,
    /** Updates cleared a moment ago and still undoable; they are hidden but not yet dismissed on the server. */
    val cleared: Set<String> = emptySet(),
    val line: InboxLine? = null,
    val checkedAt: String = "",
    val banner: InboxBanner? = null,
    /** An approval that was just allowed: the page that says what happens next and offers Keep going. */
    val allowed: Allowed? = null,
    /** Requests answered a moment ago, which their chat shows with the answer in place of the card. */
    val resolved: List<Resolved> = emptyList(),
    /** A new sign-in the owner asked to sign out: the red question shows until they answer it. */
    val askSignOut: InboxCard? = null,
    val signingOut: Boolean = false,
    val signOutError: String? = null,
    /** HQ's own count of decisions only the owner can make; null from an HQ that does not count them. */
    val ownerOnlyCount: Int? = null,
    /** True when this HQ says itself where each item goes. */
    val sectioned: Boolean = false,
    /** Done rows whose Restore is in flight: the button waits so a second tap cannot repeat it. */
    val restoring: Set<String> = emptySet(),
    /** Shipped starter sets loaded from HQ so sandbox access cards show what a starter includes. */
    val sandboxStarters: List<SandboxGrantProfile> = emptyList(),
    /** The sites HQ reads without asking, shown in Done with a Remove for each. */
    val sites: List<String> = emptyList(),
    /** Requests for secret values waiting on the owner, and the receipts of those just answered. */
    val secrets: List<PendingSecret> = emptyList(),
    val secretReceipts: List<SecretReceipt> = emptyList(),
    /** The words of a circle HQ just started wait to be written down. */
    val kibiina: KibiinaWaiting? = null,
    /** Approve all (low risk): a tap is on its way, and what the last one did in words. */
    val batchBusy: Boolean = false,
    val batchNote: String? = null,
    /** Finished notes HQ can file together (see [HandoffDesk]), and what the last tap did. */
    val handoffsSafe: Int = 0,
    val handoffBusy: Boolean = false,
    val handoffNote: String? = null,
) {
    /** The updates not yet read: what Activity counts. */
    val unreadUpdates: List<InboxCard> get() = ActivityWords.unread(shownUpdates)
    val shownNeeds: List<InboxCard> get() = needs.filter { it.id !in cleared }
    val shownUpdates: List<InboxCard> get() = updates.filter { it.id !in cleared }
    /** What is stopped until the owner acts: the first screen's cards, and what the bar counts. */
    val mine: List<InboxCard> get() = InboxSections.needs(shownNeeds)
    /** Still waiting, but never asking for attention: reached from the history. */
    val alsoWaiting: List<InboxCard> get() = InboxSections.alsoWaiting(shownNeeds)
    /** The results worth a line under "While you were away"; they go once the owner has seen them. */
    val away: List<InboxCard> get() = InboxSections.away(shownNeeds, shownUpdates, sectioned)
    val badge: Int get() = (ownerOnlyCount ?: (mine.size + secrets.size)) + (if (kibiina != null) 1 else 0)

    /** HQ did not answer and nothing was ever read, so an empty Updates or Done tab would read as "nothing happened". */
    val unanswered: Boolean get() = loaded && offline && needs.isEmpty() && updates.isEmpty() && done.isEmpty()

}

/** A voice approval just allowed: [at] is the time it was allowed, [sent] after Keep going has been sent. */
data class Allowed(val card: InboxCard, val at: String, val sent: Boolean = false)

/** A request answered a moment ago; its chat shows the answer where the card was, for [RESOLVED_SHOW_MS]. */
data class Resolved(val card: InboxCard, val allowed: Boolean, /** For a question HQ asked: the owner's choice in words, shown in place of Allowed or Not now. */ val said: String? = null)

const val RESOLVED_SHOW_MS = 4_000L

/** How long what Approve all did stays said on its offer. */
const val BATCH_NOTE_MS = 8_000L

class InboxActions(
    val onRefresh: () -> Unit = {},
    val onTab: (InboxTab) -> Unit = {},
    val onAllow: (InboxCard) -> Unit = {},
    val onAllowSite: (InboxCard) -> Unit = {},
    val onAllowPattern: (InboxCard) -> Unit = {},
    val onAllowRule: (InboxCard) -> Unit = {},
    val onNotNow: (InboxCard) -> Unit = {},
    /** A no to a connection's request that says why. */
    val onDeclineWith: (InboxCard, String) -> Unit = { _, _ -> },
    /** Opens a vault file a request would send. */
    val onOpenRequestFile: (InboxCard, String, String) -> Unit = { _, _, _ -> },
    val onSandboxGrantAnswer: (InboxCard, SandboxGrantAnswer) -> Unit = { _, _ -> },
    val onDetails: (InboxCard?) -> Unit = {},
    val onClear: (InboxCard) -> Unit = {},
    val onClearAll: () -> Unit = {},
    val onUndo: () -> Unit = {},
    val onDismissLine: () -> Unit = {},
    val onBannerNotNow: () -> Unit = {},
    var onServerOpen: () -> Unit = {},
    val onKeepGoing: (Allowed) -> Unit = {},
    val onAllowedDone: () -> Unit = {},
    val onAskSignOut: (InboxCard?) -> Unit = {},
    val onSignOutConfirm: () -> Unit = {},
    val onClearHelpers: () -> Unit = {},
    val onRestore: (DoneEntry) -> Unit = {},
    /** A Later row's button: asks HQ to bring the offer back, then [onBroughtBack] takes the person to the chat. */
    val onBringBack: (InboxCard) -> Unit = {},
    var onBroughtBack: (String?) -> Unit = {},
    /** A reminder's Done. */
    val onReminderDone: (InboxCard) -> Unit = {},
    /** A reminder's Snooze: it rings again at this time, in epoch seconds. */
    val onReminderSnooze: (InboxCard, Long) -> Unit = { _, _ -> },
    /** A question HQ asked, answered: `{question id: {options, other}}`, and the owner's choice in words for the line that confirms it. */
    val onAskAnswer: (InboxCard, org.json.JSONObject, String) -> Unit = { _, _, _ -> },
    /** Not now on a question: it stays open and HQ asks again later. */
    val onAskNotNow: (InboxCard) -> Unit = {},
    /** Approve all (low risk): the cards HQ marked batchable, approved together. */
    val onFileHandoffs: () -> Unit = {},
    val onApproveLowRisk: (List<InboxCard>) -> Unit = {},
    /** Marks every update read ("Mark all as read"). */
    val onReadAll: () -> Unit = {},
    /** Marks one update read: the person opened it. */
    val onRead: (InboxCard) -> Unit = {},
    /** Marks a screenful and more read at once: the person left the Inbox with these on it. */
    val onSeen: (List<InboxCard>) -> Unit = { it.forEach(onRead) },
    /** Removes a site from the ones HQ reads without asking; HQ asks again next time. */
    val onForgetSite: (String) -> Unit = {},
    /** Empties the Done list. */
    val onClearDone: () -> Unit = {},
    /** Puts back every request HQ stopped waiting on. */
    val onRestoreAll: () -> Unit = {},
    /** Fetches the file an item hands over and opens it in whichever app handles that kind of file. */
    val onOpenFile: (InboxCard) -> Unit = {},
    /** The secret card's two answers go to HQ, and a resolution is handed back so the card can give way to its receipt. */
    val onSecretFulfill: suspend (String, Map<String, String>) -> SecretResolution = { id, _ -> throw HqUnavailable("no HQ for $id") },
    val onSecretCancel: suspend (String) -> SecretResolution = { id -> throw HqUnavailable("no HQ for $id") },
    val onSecretResolved: (SecretResolution) -> Unit = {},
    /** The new circle's words: read when the owner asks to see them, forgotten when they are written down. */
    val onKibiinaShow: suspend () -> List<String> = { throw HqUnavailable("no HQ for the words") },
    val onKibiinaDone: suspend () -> Unit = {},
)

class InboxViewModel(app: Application) : AndroidViewModel(app) {
    private val services = HqServices.get(app)
    private val client = services.client
    private var readAt = 0L
    private val _state = MutableStateFlow(InboxUi())
    val state: StateFlow<InboxUi> = _state
    private val queue = ClearQueue({ id -> client.answerNotification(id, "dismiss") }, { id -> Undo.restore(ClientRestore(client), UndoKind.Notification, id) })
    private var frozen = false
    private val bringing = BringBackGuard()
    private val reads = ReadOrder()
    private val answered = AnsweredCards()

    val actions = InboxActions(
        onRefresh = { viewModelScope.launch { refresh() } }, onTab = ::selectTab, onAllow = { answer(it, allow = true) }, onAllowSite = { answer(it, allow = true, action = "approve_site") }, onAllowPattern = { answer(it, allow = true, action = "approve_pattern") }, onAllowRule = { answer(it, allow = true, action = InboxWords.ALLOW_RULE_ACTION) }, onNotNow = { answer(it, allow = false) },
        onDeclineWith = { card, note -> answer(card, allow = false, note = note) }, onOpenRequestFile = { card, path, name -> openPath(card, path, name) },
        onSandboxGrantAnswer = ::answerSandboxGrant,
        onDetails = { c -> _state.update { it.copy(details = c) } }, onClear = { clear(listOf(it)) },
        onClearAll = { clear(_state.value.shownUpdates) }, onUndo = ::undo, onDismissLine = { queue.latest()?.let { queue.expire(it) }; _state.update { it.copy(line = null) } },
        onBannerNotNow = { NotifAccess.snooze(getApplication()); refreshBanner() },
        onKeepGoing = ::keepGoing, onAllowedDone = { _state.update { it.copy(allowed = null) } },
        onAskSignOut = { c -> _state.update { it.copy(askSignOut = c, signOutError = null) } }, onSignOutConfirm = ::signOut,
        onClearHelpers = { clear(NeedsLayout.oldHelpers(_state.value.shownNeeds)) }, onRestore = ::restoreDone, onBringBack = ::bringBack, onOpenFile = ::openFile,
        onReminderDone = { answerReminder(it, "done", null) }, onReminderSnooze = { c, until -> answerReminder(c, "snooze", until) },
        onAskAnswer = ::answerAsk, onAskNotNow = ::putOffAsk, onApproveLowRisk = ::approveLowRisk, onFileHandoffs = ::fileHandoffs,
        onSecretFulfill = { id, values -> client.fulfillSecret(id, values) }, onSecretCancel = { id -> client.cancelSecret(id) }, onSecretResolved = ::secretResolved,
        onKibiinaShow = { client.kibiinaWords() }, onKibiinaDone = { client.forgetKibiinaWords(); _state.update { it.copy(kibiina = null) } },
        onReadAll = ::readAll, onRead = ::markRead, onSeen = ::markRead, onForgetSite = ::forgetSite, onClearDone = ::clearDone, onRestoreAll = ::restoreAllGone,
    )

    init {
        // What waited at the last read shows first; the read below replaces it. Read off the main thread: the kept list can be
        // hundreds of items long, and the first screen must not wait for it.
        viewModelScope.launch {
            val (kept, needs) = withContext(Dispatchers.IO) { InboxCache.load(app)?.let { it to inboxLists(it.items, emptyList()).needs } } ?: return@launch
            _state.update { if (it.loaded || frozen) it else it.copy(needs = needs, ownerOnlyCount = kept.needsOwnerOnly, sectioned = kept.sectioned) }
        }
        // The socket says when something waiting moved, so a card shows with its notice. The timer is the fallback: with no
        // socket it reads every beat, with one only once a minute has passed without a read.
        viewModelScope.launch {
            pollWhileShown(POLL_MS) {
                val fresh = System.currentTimeMillis() - readAt < LIVE_FALLBACK_MS
                if (!frozen && !(services.connection.connected.value && fresh)) refresh()
            }
        }
        viewModelScope.launch { readWhenMoved(services.inboxMoved) { if (!frozen) refresh() } }
    }

    /** Reads the inbox now rather than at the next poll: a chat that waits for an answer shows its request at once. */
    suspend fun refreshNow() {
        if (!frozen) refresh()
    }

    fun freeze(fixed: InboxUi) {
        frozen = true
        _state.value = fixed
    }

    /** Opens one item on its own page, once the list has it: a notification or a link can arrive before the first read. */
    /** Opens one waiting item's page; [onGone] when it no longer waits, so the tap still lands somewhere. */
    fun openItem(id: String, onGone: () -> Unit = {}) {
        viewModelScope.launch {
            if (_state.value.needs.none { it.id == id }) refresh()
            val card = _state.value.needs.firstOrNull { it.id == id }
            if (card != null) _state.update { it.copy(details = card) } else onGone()
        }
    }

    /** How many things are waiting on the owner, for the badge on the nav bar. */
    val badge: Int get() = _state.value.badge

    /** Re-reads whether the banner shows: on every poll and when the app comes back from Android settings. */
    fun refreshBanner() {
        if (frozen) return
        val c = getApplication<Application>()
        val banner = NotifAccess.banner(NotifAccess.read(c), NotifAccess.snoozeUntil(c), System.currentTimeMillis(), NotifAccess.waited(c))
        _state.update { it.copy(banner = banner) }
    }

    suspend fun refresh() {
        refreshBanner()
        val turn = reads.begin()
        readAt = System.currentTimeMillis()
        coroutineScope {
            // Asked together: none of these needs another's answer, and one after the other the waiting cards came after their sum.
            val historyRead = async { try { client.notifications("history", HISTORY_LIMIT) } catch (e: HqUnavailable) { null } }
            // An HQ without the route (older build) says so: no requests. A link that failed says nothing, and the card stays with what was typed into it.
            val secretsRead = async { try { client.pendingSecrets() } catch (e: HqUnavailable) { secretsAfter(e, _state.value.secrets) } }
            val kibiinaRead = async { try { client.kibiinaWaiting() } catch (e: HqUnavailable) { kibiinaAfter(e, _state.value.kibiina) } }
            if (_state.value.tab == InboxTab.Done) launch { loadSites() }
            val pending = try { client.notifications("pending", PENDING_LIMIT, keep = { InboxCache.save(getApplication(), it) }) } catch (e: HqUnavailable) { null }
            if (frozen) return@coroutineScope
            if (pending == null) {
                if (reads.lands(turn)) _state.update { it.copy(loaded = true, offline = true) }
                return@coroutineScope
            }
            // The waiting cards show as soon as their own list is here: history is longer, and only Done and the counts below need it.
            val waiting = withContext(Dispatchers.Default) { inboxLists(pending.items, emptyList()) }
            val needs = withGrantDetails(withDeviceNames(waiting.needs))
            if (frozen || !reads.lands(turn)) return@coroutineScope
            val leaving = queue.pending + answered.ids
            val shown = needs.filter { n -> !leaving.containsAll(n.ids) }
            _state.update { it.copy(loaded = true, offline = false, needs = shown, updates = waiting.updates.filter { u -> !leaving.containsAll(u.ids) }, details = it.details?.let { d -> shown.firstOrNull { n -> n.id == d.id } }, ownerOnlyCount = pending.needsOwnerOnly, sectioned = pending.sectioned, checkedAt = InboxWords.clock(java.time.OffsetDateTime.now().toString())) }
            val history = historyRead.await()
            if (frozen) return@coroutineScope
            val starters = if (needs.any { it.kind == CardKind.SandboxGrant }) {
                try { client.sandboxGrantStarters() } catch (e: HqUnavailable) { _state.value.sandboxStarters }
            } else {
                _state.value.sandboxStarters
            }
            // Asked only when two or more pieces of finished work wait; an HQ without the route has none to offer.
            val handoffsSafe = if (needs.count { it.sourceTask == HandoffDesk.SOURCE } < HandoffDesk.MIN) 0 else
                try { HandoffDesk.safeCount(client.handoffs(), needs) } catch (e: HqUnavailable) { 0 }
            val secrets = secretsRead.await()
            val kibiina = kibiinaRead.await()
            val done = withContext(Dispatchers.Default) { inboxDone(history?.items.orEmpty()) }
            if (!reads.lands(turn)) return@coroutineScope
            // A poll that began before an answer landed must not bring its card back beside the receipt.
            _state.update { it.copy(secrets = secrets.filter { s -> it.secretReceipts.none { r -> r.resolution.requestId == s.requestId } }, done = done, handoffsSafe = handoffsSafe, sandboxStarters = starters, kibiina = kibiina) }
        }
    }

    /** Reads again after the owner answered something, and drops any read already on its way: that one still lists what was answered. */
    private suspend fun readAgain() {
        reads.outdate()
        refresh()
    }

    /** A secret request was answered: its card gives way to a receipt now, not at the next poll. */
    private fun secretResolved(res: SecretResolution) {
        _state.update { ui ->
            val asked = ui.secrets.firstOrNull { it.requestId == res.requestId }
            val kept = (ui.secretReceipts + SecretReceipt(res, asked?.threadId)).distinctBy { it.resolution.requestId }.takeLast(MAX_SECRET_RECEIPTS)
            ui.copy(secrets = ui.secrets.filter { it.requestId != res.requestId }, secretReceipts = kept)
        }
        viewModelScope.launch {
            readAgain()
            // The receipt holds a chat's slot, so it goes after a while; Done keeps the lasting record.
            kotlinx.coroutines.delay(SECRET_RECEIPT_KEEP_MS)
            _state.update { ui -> ui.copy(secretReceipts = ui.secretReceipts.filter { it.resolution.requestId != res.requestId }) }
        }
    }

    /** Names each new sign-in's device from HQ's device list; one it cannot read keeps the plain "A new device". */
    private suspend fun withDeviceNames(needs: List<InboxCard>): List<InboxCard> {
        if (needs.none { it.kind == CardKind.SignIn }) return needs
        val labels = try {
            val list = client.json("/api/auth/devices").optJSONArray("devices")
            (0 until (list?.length() ?: 0)).associate { i -> list!!.getJSONObject(i).let { d -> d.optString("id") to d.optString("label") } }
        } catch (e: HqUnavailable) { emptyMap() }
        return needs.map { c -> if (c.kind == CardKind.SignIn) c.copy(deviceLabel = labels[c.signInDevice]?.ifBlank { null }) else c }
    }

    /** Enriches pending sandbox-grants items with task id and exact resource from GET /api/sandbox-grants. */
    private suspend fun withGrantDetails(needs: List<InboxCard>): List<InboxCard> {
        if (needs.none { it.kind == CardKind.SandboxGrant }) return needs
        val grants = try { client.sandboxGrants() } catch (e: HqUnavailable) { emptyList() }
        if (grants.isEmpty()) return needs
        return needs.map { c ->
            if (c.kind == CardKind.SandboxGrant && c.sandboxGrant != null) {
                val enriched = SandboxGrantWords.enrich(c.sandboxGrant, grants)
                c.copy(sandboxGrant = enriched, sessionId = enriched.sessionId, body = enriched.resource)
            } else c
        }
    }

    /** Signs the new sign-in's device out after the red question; HQ settles its inbox item when the device goes. */
    private fun signOut() {
        val card = _state.value.askSignOut ?: return
        val device = card.signInDevice ?: return
        if (_state.value.signingOut) return
        _state.update { it.copy(signingOut = true, signOutError = null) }
        viewModelScope.launch {
            val ctx = getApplication<Application>()
            val name = card.deviceLabel ?: ctx.getString(R.string.new_signin_unknown)
            val failed = try { client.deleteAt("/api/auth/devices/${java.net.URLEncoder.encode(device, "UTF-8")}"); false } catch (e: HqUnavailable) { e.status != HTTP_NOT_FOUND }
            _state.update {
                if (failed) it.copy(signingOut = false, signOutError = ctx.getString(R.string.fail_sign_out_no_reply, name))
                else it.copy(signingOut = false, askSignOut = null, details = null, line = InboxLine(ctx.getString(R.string.sign_out_device_done, name)))
            }
            readAgain()
        }
    }

    /** One follow-up in the same chat, marked spoken: HQ stopped to wait for the OK and this asks it to finish. */
    private fun keepGoing(a: Allowed) {
        val thread = a.card.threadId ?: return
        val words = getApplication<Application>().getString(R.string.chat_approval_followup)
        val sent = HqServices.get(getApplication()).connection.sendChat(words, thread, VoiceTurn.newClientId(), source = StoredMessage.SPOKEN)
        if (sent) _state.update { it.copy(allowed = it.allowed?.copy(sent = true)) }
    }

    /** The server engages the row and puts the offer back at the end of its chat; a refusal says so in the line and leaves the row. */
    private fun bringBack(card: InboxCard) {
        if (!bringing.begin(card.id)) return
        viewModelScope.launch {
            try {
                client.answerNotification(card.id, "open")
            } catch (e: HqUnavailable) {
                _state.update { it.copy(line = InboxLine(getApplication<Application>().getString(R.string.inbox_bring_back_failed))) }
                return@launch
            } finally {
                bringing.end(card.id)
            }
            readAgain()
            actions.onBroughtBack(ChatLink.threadOf(card.link))
        }
    }

    /** Fetches the item's file to the app's cache with the owner's own sign-in and hands it to the app that opens that kind of file. */
    private fun openFile(card: InboxCard) {
        openPath(card, card.file ?: return, card.fileName ?: return)
    }

    private fun openPath(card: InboxCard, path: String, name: String) {
        viewModelScope.launch {
            val app = getApplication<Application>()
            val failed = { _state.update { it.copy(line = InboxLine(app.getString(R.string.chat_file_link_missing))) } }
            try {
                val dest = java.io.File(app.cacheDir, "chat-files/${name.replace('/', '_')}")
                client.download(path, dest)
                if (example.hq.spike.ui.page.SealedPage.isPage(name)) {
                    example.hq.spike.ui.page.SealedPage.open(app, dest)
                } else {
                    val uri = androidx.core.content.FileProvider.getUriForFile(app, "${app.packageName}.files", dest)
                    val mime = android.webkit.MimeTypeMap.getSingleton().getMimeTypeFromExtension(name.substringAfterLast('.', "").lowercase()) ?: "*/*"
                    app.startActivity(
                        android.content.Intent(android.content.Intent.ACTION_VIEW).setDataAndType(uri, mime)
                            .addFlags(android.content.Intent.FLAG_GRANT_READ_URI_PERMISSION or android.content.Intent.FLAG_ACTIVITY_NEW_TASK),
                    )
                }
                // Opening what a request would send is not reading the request.
                if (path == card.file) actions.onRead(card)
            } catch (e: HqUnavailable) {
                failed()
            } catch (e: android.content.ActivityNotFoundException) {
                failed()
            }
        }
    }

    /**
     * Runs one notification answer with shared in-flight guard, 409 handling and failure reporting. With [leavesAtOnce]
     * the card goes with the tap rather than with HQ's reply, and comes back, saying why, if HQ did not take the answer.
     */
    private fun submitAnswer(card: InboxCard, leavesAtOnce: Boolean = false, run: suspend () -> Unit) {
        if (_state.value.answering[card.id] == Answer.Sending) return
        val kept = if (leavesAtOnce) answered.take(_state.value.needs, card) else _state.value.needs
        _state.update { it.copy(answering = it.answering + (card.id to Answer.Sending), needs = kept, details = if (leavesAtOnce) null else it.details) }
        viewModelScope.launch {
            try {
                run()
            } catch (e: HqUnavailable) {
                when {
                    e.status == HqClient.HTTP_CONFLICT || e.message?.contains("HTTP 409") == true -> {
                        // A question says which it was (answered, dismissed or lapsed) in the server's own plain words.
                        val said = e.serverMessage?.takeIf { card.kind == CardKind.Ask && it.isNotBlank() } ?: "Already answered."
                        _state.update { it.copy(answering = it.answering - card.id, details = null, line = InboxLine(said)) }
                        readAgain()
                    }
                    e.status == HqClient.HTTP_BAD_REQUEST && !e.serverMessage.isNullOrBlank() -> failed(card, e.serverMessage)
                    else -> failed(card, "Couldn't send your answer. HQ didn't answer in time. It may be restarting.")
                }
            } finally {
                answered.done(card)
            }
        }
    }

    /** Says why on the card. One that left with the tap is put back where it was, and the reason is also said over the screen. */
    private fun failed(card: InboxCard, reason: String) {
        val back = answered.putBack(_state.value.needs, card)
        _state.update {
            it.copy(
                answering = it.answering + (card.id to Answer.Failed(reason)),
                needs = back ?: it.needs,
                line = if (back != null) InboxLine(reason) else it.line,
            )
        }
    }

    private fun answerSandboxGrant(card: InboxCard, choice: SandboxGrantAnswer) = submitAnswer(card, leavesAtOnce = true) {
        client.answerNotification(card.id, choice.action, choice.starter)
        _state.update {
            it.copy(
                answering = it.answering - card.id,
                details = null,
                line = InboxLine(answeredLine(card.kind, choice.isAllow)),
                needs = it.needs.filter { n -> n.id !in card.ids },
            )
        }
        showResolved(card, choice.isAllow)
        readAgain()
    }

    /** Done or Snooze on a reminder's ping; HQ moves the reminder and takes the ping out of the list. */
    private fun answerReminder(card: InboxCard, action: String, until: Long?) = submitAnswer(card) {
        client.answerNotification(card.id, action, until = until)
        _state.update { it.copy(answering = it.answering - card.id, details = null, line = InboxLine(if (action == "done") "Done." else "Snoozed.")) }
        readAgain()
    }

    /** The owner's answers to a question HQ asked. The card leaves at once; a 409 (answered or lapsed first) is said by [submitAnswer]. */
    private fun answerAsk(card: InboxCard, answers: org.json.JSONObject, words: String) = submitAnswer(card) {
        val ask = card.ask ?: return@submitAnswer
        val line = client.answerAsk(ask.askId, answers)
        // An answer that sets work going says so in the chat, as the owner's own message; a refusal is the server's own words.
        val app = getApplication<Application>()
        val sent = example.hq.spike.data.AskLine.deliver(app, ask.askId, line)
        _state.update {
            it.copy(
                answering = it.answering - card.id, details = null,
                line = InboxLine(InboxWords.askAnswered(sent, line.refused, app.getString(R.string.ask_answered, words), app.getString(R.string.ask_answered_not_sent))),
                needs = it.needs.filter { n -> n.id !in card.ids },
            )
        }
        showResolved(card, allowed = true, said = words)
        readAgain()
    }

    /** Not now on a question: it stays on the list and HQ asks again after the wait. */
    private fun putOffAsk(card: InboxCard) = submitAnswer(card) {
        val ask = card.ask ?: return@submitAnswer
        client.snoozeAsk(ask.askId)
        _state.update { it.copy(answering = it.answering - card.id, details = null, line = InboxLine(getApplication<Application>().getString(R.string.ask_back_later))) }
        readAgain()
    }

    /** Approve all (low risk). HQ checks each card again; what it leaves waiting keeps its own card, and the count is said on the offer. */
    private fun approveLowRisk(cards: List<InboxCard>) {
        if (_state.value.batchBusy || cards.size < 2) return
        _state.update { it.copy(batchBusy = true, batchNote = null) }
        viewModelScope.launch {
            val app = getApplication<Application>()
            val note = try {
                val r = client.approveLowRisk(cards.map { it.id })
                if (r.left > 0) app.getString(R.string.batch_approve_partial, r.approved.toString(), r.left.toString())
                else app.resources.getQuantityString(R.plurals.batch_approve_done, r.approved, r.approved.toString())
            } catch (e: HqUnavailable) {
                app.getString(R.string.batch_approve_failed)
            }
            _state.update { it.copy(batchBusy = false, batchNote = note) }
            readAgain()
            kotlinx.coroutines.delay(BATCH_NOTE_MS)
            _state.update { if (it.batchNote == note) it.copy(batchNote = null) else it }
        }
    }

    /** Shows the answer where the card was for a moment, so answering from a chat is seen to have worked. */
    private fun showResolved(card: InboxCard, allowed: Boolean, said: String? = null) {
        val entry = Resolved(card, allowed, said)
        _state.update { it.copy(resolved = it.resolved.filter { r -> r.card.id != card.id } + entry) }
        viewModelScope.launch {
            kotlinx.coroutines.delay(RESOLVED_SHOW_MS)
            _state.update { it.copy(resolved = it.resolved - entry) }
        }
    }

    private fun answer(card: InboxCard, allow: Boolean, action: String? = null, note: String? = null) = submitAnswer(card, leavesAtOnce = true) {
        if (card.dialog != null) {
            // The server answers the dialog it read, and refuses one that moved on (409, handled by submitAnswer).
            client.answerDialog(card.id, if (allow) "approve" else "decline")
        } else if (card.kind == CardKind.SandboxGrant) {
            client.answerNotification(card.id, if (allow) "approve" else "dismiss")
        } else {
            // A helper is answered in its own terminal first, and only if its screen still shows the dialog this card quoted.
            if (card.kind == CardKind.HelperAsks && card.sessionId != null && !answerHelper(card, if (allow) "enter" else "esc")) return@submitAnswer
            client.answerNotification(card.id, action ?: InboxWords.actionFor(card.kind, allow), note = note)
        }
        val spoken = allow && card.kind == CardKind.Approval && card.quote != null && card.threadId != null
        // The card leaves now, not after the refresh below has read the lists again: that read is several requests one after another.
        _state.update {
            it.copy(
                answering = it.answering - card.id, details = null, line = InboxLine(answeredLine(card.kind, allow)),
                allowed = if (spoken) Allowed(card, InboxWords.clock(java.time.OffsetDateTime.now().toString())) else it.allowed,
                needs = it.needs.filter { n -> n.id !in card.ids },
            )
        }
        if (card.kind == CardKind.Approval || card.kind == CardKind.SandboxGrant || card.kind == CardKind.HelperAsks) showResolved(card, allow)
        readAgain()
    }

    private fun answeredLine(kind: CardKind, allow: Boolean): String {
        val stopped = when (kind) {
            CardKind.DeskCap -> if (allow) R.string.desk_cap_raised else R.string.desk_cap_stopped
            CardKind.PausedHelper -> if (allow) R.string.paused_helper_resumed else R.string.paused_helper_stopped
            CardKind.Approval, CardKind.HelperAsks, CardKind.SandboxGrant -> if (allow) R.string.inbox_answer_allowed else R.string.helpers_answer_not_now_nothing
            else -> if (allow) R.string.inbox_answer_allowed else R.string.inbox_put_off
        }
        return getApplication<Application>().getString(stopped)
    }

    /** File the finished notes that are safe to file together; HQ checks each one again. */
    private fun fileHandoffs() {
        if (_state.value.handoffBusy) return
        _state.update { it.copy(handoffBusy = true, handoffNote = null) }
        viewModelScope.launch {
            val app = getApplication<Application>()
            val note = try {
                val r = client.fileSafeHandoffs()
                if (r.failed > 0) app.getString(R.string.handoff_desk_partial, r.filed.toString(), r.failed.toString())
                else app.resources.getQuantityString(R.plurals.handoff_desk_done, r.filed, r.filed.toString())
            } catch (e: HqUnavailable) {
                app.getString(R.string.handoff_desk_failed)
            }
            _state.update { it.copy(handoffBusy = false, handoffNote = note) }
            readAgain()
            kotlinx.coroutines.delay(BATCH_NOTE_MS)
            _state.update { if (it.handoffNote == note) it.copy(handoffNote = null) else it }
        }
    }

    /** Sends [key] to the helper if its live screen still shows the quoted dialog; says why and returns false if not. */
    private suspend fun answerHelper(card: InboxCard, key: String): Boolean {
        val screen = client.helperScreen(card.sessionId!!, CHECK_LINES)
        val check = HelperWords.checkAnswer(HelperWords.blocked(card.excerpt), screen.lines, key, screen.live)
        if (check != AnswerCheck.Ok) {
            failed(card, HelperWords.checkWords(example.hq.spike.ui.shell.Words.of(getApplication<Application>()), check))
            readAgain()
            return false
        }
        try {
            client.sendSessionKeys(card.sessionId, listOf(key))
        } catch (e: HqUnavailable) {
            if (e.message?.contains("HTTP 409") != true) throw e
            failed(card, "That helper is no longer running.")
            return false
        }
        return true
    }

    /** Hides the cards at once and dismisses them in the background, one clear after another; Undo restores what was dismissed. */
    private fun clear(cards: List<InboxCard>) {
        if (cards.isEmpty()) return
        val app = getApplication<Application>()
        val ids = cards.flatMap { it.ids }
        val line = app.resources.getQuantityString(ClearWords.plural(cards), cards.size, cards.size)
        _state.update { it.copy(line = InboxLine(line, app.getString(R.string.undo)), updates = it.updates.filter { u -> u.id !in ids }, needs = it.needs.filter { n -> n.id !in ids }) }
        val batch = queue.begin(cards)
        viewModelScope.launch { queue.run(batch); readAgain() }
    }

    private fun undo() {
        val app = getApplication<Application>()
        viewModelScope.launch {
            val undone = queue.undo() ?: return@launch
            val cards = undone.cards
            _state.update {
                it.copy(
                    line = if (undone.late) InboxLine(Undo.failLine(app, UndoResult.TooLate).orEmpty()) else null,
                    updates = (it.updates + cards.filter { c -> c.kind == CardKind.Update }).distinctBy { u -> u.id },
                    needs = (it.needs + cards.filter { c -> c.kind != CardKind.Update }).distinctBy { n -> n.id },
                )
            }
            readAgain()
        }
    }

    private fun selectTab(tab: InboxTab) {
        _state.update { it.copy(tab = tab) }
        if (tab == InboxTab.Done) viewModelScope.launch { loadSites() }
    }

    /** The sites the owner allowed in three chats or more; read only while Done is open, since nothing else shows them here. */
    private suspend fun loadSites() {
        if (frozen) return
        val sites = try {
            client.json("/api/fetch-sites").optJSONArray("sites")?.let { a -> (0 until a.length()).map(a::getString) }
        } catch (e: HqUnavailable) { null } ?: return
        _state.update { it.copy(sites = sites) }
    }

    private fun forgetSite(site: String) {
        viewModelScope.launch {
            val gone = try { client.deleteAt("/api/fetch-sites/${java.net.URLEncoder.encode(site, "UTF-8")}"); true } catch (e: HqUnavailable) { false }
            if (gone) _state.update { it.copy(sites = it.sites - site) }
        }
    }

    /** Marks the updates read on the screen at once and tells HQ; the next read of HQ's own flag settles it if HQ could not be told. */
    private fun readAll() {
        _state.update { it.copy(updates = it.updates.map { u -> u.copy(read = true) }) }
        viewModelScope.launch {
            try { client.markAllRead() } catch (e: HqUnavailable) { /* the next poll shows what HQ holds */ }
            readAgain()
        }
    }

    private fun markRead(card: InboxCard) = markRead(listOf(card))

    /** One change on screen however many there are: leaving the Inbox marks every line seen, which can be hundreds. */
    private fun markRead(cards: List<InboxCard>) {
        val unread = cards.filter { it.read == false }
        if (unread.isEmpty()) return
        val seen = unread.mapTo(HashSet()) { it.id }
        _state.update { it.copy(updates = it.updates.map { u -> if (u.id in seen) u.copy(read = true) else u }) }
        viewModelScope.launch {
            try { unread.forEach { card -> card.ids.forEach { client.markRead(it) } } } catch (e: HqUnavailable) { /* the next poll shows what HQ holds */ }
        }
    }

    private fun clearDone() {
        val app = getApplication<Application>()
        viewModelScope.launch {
            val cleared = try { client.clearDone(); true } catch (e: HqUnavailable) { false }
            _state.update { it.copy(done = if (cleared) emptyList() else it.done, line = InboxLine(app.getString(if (cleared) R.string.inbox_done_cleared else R.string.activity_clear_failed))) }
            readAgain()
        }
    }

    /** Restores every request HQ stopped waiting on, one after another; the line says how many came back, or that it is too late. */
    private fun restoreAllGone() {
        val app = getApplication<Application>()
        val ids = ActivityWords.gone(_state.value.done).map { it.id }.filter { it !in _state.value.restoring }
        if (ids.isEmpty()) return
        _state.update { it.copy(restoring = it.restoring + ids) }
        viewModelScope.launch {
            var restored = 0
            var late = false
            for (id in ids) when (Undo.restore(ClientRestore(client), UndoKind.Notification, id)) {
                UndoResult.Done -> restored++
                UndoResult.TooLate -> late = true
                else -> Unit
            }
            val line = when {
                restored > 0 -> app.resources.getQuantityString(R.plurals.inbox_gone_restored, restored, restored)
                late -> app.getString(R.string.fail_undo_too_late)
                else -> null
            }
            _state.update { it.copy(restoring = it.restoring - ids.toSet(), line = line?.let { text -> InboxLine(text) }) }
            readAgain()
        }
    }

    /** Puts back a request HQ stopped waiting on. A refusal (HQ's 409) says it is too late, in the same words as Undo. */
    private fun restoreDone(entry: DoneEntry) {
        if (entry.id in _state.value.restoring) return
        val app = getApplication<Application>()
        _state.update { it.copy(restoring = it.restoring + entry.id) }
        viewModelScope.launch {
            val result = Undo.restore(ClientRestore(client), UndoKind.Notification, entry.id)
            _state.update { it.copy(restoring = it.restoring - entry.id, line = Undo.failLine(app, result)?.let { text -> InboxLine(text) }) }
            readAgain()
        }
    }

    private companion object {
        const val POLL_MS = 20_000L
        private const val LIVE_FALLBACK_MS = 60_000L
        const val HISTORY_LIMIT = 200
        const val PENDING_LIMIT = 500
        const val HTTP_NOT_FOUND = 404
        /** More lines than the Helpers poll reads, so the check never shares its cached read. */
        const val CHECK_LINES = 81
    }
}

class InboxLists(val needs: List<InboxCard>, val updates: List<InboxCard>, val done: List<DoneEntry>)

internal val NEEDS_ORDER = listOf(CardKind.SignIn, CardKind.Reminder, CardKind.Ask, CardKind.HelperAsks, CardKind.SandboxGrant, CardKind.TaskReview, CardKind.Approval, CardKind.DeskCap, CardKind.PausedHelper, CardKind.HelperStuck)

/** What the three tabs show for what the server holds: things that need the owner, updates, and what the owner already decided. */
fun inboxLists(pending: List<example.hq.spike.data.HqClient.InboxItem>, history: List<example.hq.spike.data.HqClient.InboxItem>): InboxLists {
    // A secret request has its own card with the entry fields; the plain card HQ pairs with it would offer Allow on something Allow cannot answer.
    val cards = pending.filter { it.sourceTask != SECRET_REQUEST_SOURCE }.map(InboxWords::card)
    val needs = cards.filter { it.kind != CardKind.Update }
        .sortedWith(compareBy({ NEEDS_ORDER.indexOf(it.kind) }, { if (it.kind == CardKind.Approval || it.kind == CardKind.TaskReview) it.createdAt else "" }))
    return InboxLists(needs, foldUpdates(cards.filter { it.kind == CardKind.Update }), inboxDone(history))
}

/** The history's decided and gone entries, for Done. */
fun inboxDone(history: List<example.hq.spike.data.HqClient.InboxItem>): List<DoneEntry> =
    history.filter { it.kind == "action_needed" && (it.state == "approved" || it.state == "dismissed" || it.expiredReason != null) }
        .map {
            val card = InboxWords.card(it)
            val title = card.title
            if (it.expiredReason != null) DoneEntry(it.id, title, it.createdAt, expired = true, note = InboxWords.clearedNote(it.expiredReason))
            else DoneEntry(it.id, InboxWords.decidedWord(card.kind, it.state == "approved") + title, it.createdAt)
        }

private const val SAME_EVENT_SECS = 60L
private const val MAX_SECRET_RECEIPTS = 5
private const val SECRET_RECEIPT_KEEP_MS = 120_000L

/** One row per event: updates with the same words within a minute are one event. The row keeps every id, so clearing it clears them all. */
fun foldUpdates(updates: List<InboxCard>): List<InboxCard> {
    val kept = ArrayList<InboxCard>(updates.size)
    // The rows under each title and body, with each time read once. Looking through every row for every update, and reading two
    // times for each pair, held the screen still for most of a second once a few hundred updates had piled up.
    val rows = HashMap<Pair<String, String>, MutableList<Pair<Int, java.time.Instant>>>()
    for (u in updates) {
        val at = example.hq.spike.data.Instants.parse(u.createdAt)
        val words = u.title to u.body
        val i = if (at == null) null else rows[words]?.firstOrNull { kotlin.math.abs(java.time.Duration.between(at, it.second).seconds) <= SAME_EVENT_SECS }?.first
        if (i == null) {
            if (at != null) rows.getOrPut(words) { mutableListOf() }.add(kept.size to at)
            kept += u
        } else kept[i] = kept[i].copy(alsoIds = kept[i].alsoIds + u.ids, read = if (kept[i].read == false || u.read == false) false else kept[i].read ?: u.read)
    }
    return kept
}

/** The secret requests to show when HQ did not list them: none when it has no such list, the ones already on screen when it did not answer. */
internal fun secretsAfter(e: HqUnavailable, shown: List<PendingSecret>): List<PendingSecret> =
    if (e.status == HqClient.HTTP_NOT_FOUND) emptyList() else shown

/** The words to offer when HQ did not say: none when it has no such route, what was offered before when it did not answer. */
internal fun kibiinaAfter(e: HqUnavailable, shown: KibiinaWaiting?): KibiinaWaiting? =
    if (e.status == HqClient.HTTP_NOT_FOUND) null else shown
