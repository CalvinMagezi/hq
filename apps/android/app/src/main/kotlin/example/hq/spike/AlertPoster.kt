package example.hq.spike

import android.app.KeyguardManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.graphics.drawable.Icon
import android.net.Uri
import android.os.Build
import android.os.SystemClock
import android.widget.RemoteViews
import example.hq.spike.data.AskSignIn
import example.hq.spike.data.HqClient.InboxItem
import example.hq.spike.data.ReachFacts
import example.hq.spike.measure.Counter
import example.hq.spike.measure.Counters
import example.hq.spike.ui.chat.SecretGuard
import example.hq.spike.ui.inbox.CardKind
import example.hq.spike.ui.shell.Links
import example.hq.spike.ui.inbox.InboxCard
import example.hq.spike.ui.inbox.InboxWords
import org.json.JSONObject

/**
 * Turns the owner's pending items into Android notifications. While the phone is locked a notice says who and what kind
 * ([NoticeWords.general]) with Open as its only button. The details, and Decline and Allow once, are posted only while the
 * owner has details on (the default), the phone has a secure lock and it is unlocked ([detailsNow]); the hub posts the general
 * words again when the phone locks. Every notice also carries a public version for owners who hide sensitive content.
 *
 * One exception puts buttons on a locked phone ([lockAllowed]): a plain tool approval that HQ itself calls R0 or R1, with
 * nothing to read first, young enough, while "Answer from the lock screen" is on and the phone has a secure lock. It says only
 * its kind and risk, and HQ checks the answer again. R2 and R3 asks get no button until the phone is unlocked (R3 never).
 * Three or more asks that arrive while the phone is locked make one "N waiting" notice ([postLockSummary]).
 */
object AlertPoster {
    const val NEEDS = "needs"
    const val UPDATES = "updates"
    /** HQ's answers. Its own channel so they sound and pop up, on the phone and a watch, while routine updates stay silent. */
    const val REPLIES = "replies"
    const val APP_UPDATES = "app_updates"
    const val APP_BACK = "app_updates_back"
    const val DOWNLOADS = "downloads"
    const val EDGE_PROGRESS = "edge_progress"
    const val HUB = "hub_min"
    /** What a watch the owner set on this phone saw, and the ask to turn one on. */
    const val WATCHES = "watches"

    /** The running notice's first channel: Low, and importance cannot change after creation, so it was replaced. */
    const val OLD_HUB = "hub"
    const val EXTRA_NOTICE_TAP = "notice_tap"
    private const val ID_SPAN = 100_000
    private const val SDK_AUTH_ACTION = 31
    private const val ASK_QUICK_BUTTONS = 2
    private const val ASK_MAX_BUTTONS = 3
    private const val PREFS = "alerts"
    private const val SHOW_DETAILS = "show_details"
    private const val LOCK_ANSWERS = "lock_answers"
    private const val SHOW_REMINDER_TEXT = "show_reminder_text"
    private const val SHOW_REPLY_TEXT = "show_reply_text"
    private const val WRIST_MODE = "wrist_mode"
    /** An ask older than this can be denied from a watch but not allowed: allowing wants a look at the phone. */
    private const val WRIST_APPROVE_MS = 10 * 60_000L
    private const val OLD_ALLOW_ANSWERS = "allow_answers"
    private const val UPGRADE_CHECKED = "details_migrated"
    private const val UPGRADER_NOTE = "upgrader_note"
    private const val SEEN = "seen"
    private const val RESULT_KEEP_MS = 15_000L
    private const val UPDATES_PER_HOUR = 3
    private const val HOUR_MS = 3_600_000L
    private const val UPD_START = "updates_window_start"
    private const val UPD_COUNT = "updates_window_count"
    private const val UPD_FOLDED = "updates_folded_count"
    /** Asks that carry the watch's line may have their own notice this many times an hour, and this many from one poll; the rest fold into one line. */
    internal const val WRIST_PER_HOUR = 6
    internal const val WRIST_BURST = 3
    private const val WRIST_START = "wrist_window_start"
    private const val WRIST_COUNT = "wrist_window_count"
    private const val REPOSTED = "reposted_ids"
    private const val REPOSTED_CAP = 50
    /** This many asks arriving together while the phone is locked make one notice instead of one each. */
    internal const val LOCK_BATCH_AT = 3
    private const val LOCK_BATCH_TIMEOUT_MS = 30 * 60_000L
    private val answeredAt = java.util.concurrent.ConcurrentHashMap<String, Long>()

    /** Asks whose first notice said only the general words; the first one that can say more is posted again under a new id. */
    private val arrivedGeneral = java.util.concurrent.ConcurrentHashMap.newKeySet<String>()

    /** Asks already posted again under a new id, kept in the settings so a restart still finds that notice. */
    private val reposted: MutableSet<String> = java.util.concurrent.ConcurrentHashMap.newKeySet()
    @Volatile private var repostedLoaded = false
    @Volatile private var appContext: Context? = null

    /** The channels, made once at the hub's start; names come from the string catalogue. */
    @JvmStatic
    fun channels(c: Context): List<NotificationChannel> {
        appContext = c.applicationContext
        fun channel(id: String, name: Int, description: Int, importance: Int, silent: Boolean = false) =
            NotificationChannel(id, c.getString(name), importance).apply { this.description = c.getString(description); if (silent) setSound(null, null) }
        return listOf(
            channel(NEEDS, R.string.channel_needs_name, R.string.channel_needs_description, NotificationManager.IMPORTANCE_HIGH),
            channel(REPLIES, R.string.channel_replies_name, R.string.channel_replies_description, NotificationManager.IMPORTANCE_HIGH),
            channel(UPDATES, R.string.channel_updates_name, R.string.channel_updates_description, NotificationManager.IMPORTANCE_DEFAULT, silent = true),
            channel(APP_UPDATES, R.string.channel_app_updates_name, R.string.channel_app_updates_description, NotificationManager.IMPORTANCE_LOW),
            channel(APP_BACK, R.string.channel_app_back_name, R.string.channel_app_back_description, NotificationManager.IMPORTANCE_HIGH, silent = true),
            channel(DOWNLOADS, R.string.channel_downloads_name, R.string.channel_downloads_description, NotificationManager.IMPORTANCE_LOW),
            channel(EDGE_PROGRESS, R.string.channel_edge_progress_name, R.string.channel_edge_progress_description, NotificationManager.IMPORTANCE_DEFAULT, silent = true),
            channel(WATCHES, R.string.channel_watches_name, R.string.channel_watches_description, NotificationManager.IMPORTANCE_HIGH),
            channel(HUB, R.string.channel_hub_name, R.string.channel_hub_description, NotificationManager.IMPORTANCE_MIN),
        )
    }

    /** For a caller with no context at hand: the channels once any caller with one has asked for them, else none. */
    @JvmStatic
    fun channels(): List<NotificationChannel> = appContext?.let { channels(it) } ?: emptyList()

    /** The ids of the two sample asks Settings can post; an answer to one never leaves the phone. */
    const val TEST_GENERAL = "test_notice_general"
    const val TEST_DETAIL = "test_notice_detail"

    @JvmStatic
    fun isTest(id: String): Boolean = id == TEST_GENERAL || id == TEST_DETAIL

    /**
     * Posts two sample asks: one in general words, one with details and buttons, whatever the owner's switches say, so the
     * owner can see both on the phone and on a paired watch. They carry no real request, and their buttons only say what was tapped.
     */
    @JvmStatic
    fun postTest(c: Context) {
        val nm = c.getSystemService(NotificationManager::class.java)
        val facts = example.hq.spike.data.NoticeFacts(c.getString(R.string.notice_test_label), "R1", c.getString(R.string.notice_test_wrist), true)
        val card = InboxCard(
            TEST_GENERAL, CardKind.Approval, c.getString(R.string.notice_test_label), c.getString(R.string.notice_test_body), "", "",
            example.hq.spike.ui.inbox.CardIcon.Info, null, true, "Allow", null, "", "pending", notice = facts,
        )
        nm.notify(notificationId(TEST_GENERAL), build(c, card, details = false, quiet = false))
        nm.notify(notificationId(TEST_DETAIL), build(c, card.copy(id = TEST_DETAIL), details = true, quiet = false))
    }

    /** What a tap on a sample's button says: the button, and that nothing was sent. */
    @JvmStatic
    fun testAnswered(c: Context, id: String, answer: String) {
        val nm = c.getSystemService(NotificationManager::class.java)
        val button = c.getString(if (answer == "approve") R.string.notice_action_allow_once else R.string.notice_action_decline)
        nm.notify(
            notificationId(id),
            simple(c, NEEDS, c.getString(R.string.notice_test_answered_title), c.getString(R.string.notice_test_answered_body, button), open(c)),
        )
    }

    /** The Android notification number for an inbox id, the same each time so an answer can replace the question. */
    @JvmStatic
    fun notificationId(id: String): Int {
        loadReposted(appContext)
        return NoticeIds.FIRST_HASHED + Math.abs((if (id in reposted) "$id#2" else id).hashCode() % ID_SPAN)
    }

    private fun loadReposted(c: Context?) {
        if (repostedLoaded || c == null) return
        synchronized(reposted) {
            if (repostedLoaded) return
            c.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getString(REPOSTED, "")?.split("\n")?.filter { it.isNotBlank() }?.let { reposted.addAll(it) }
            repostedLoaded = true
        }
    }

    private fun saveReposted(c: Context) {
        c.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putString(REPOSTED, reposted.toList().takeLast(REPOSTED_CAP).joinToString("\n")).apply()
    }

    /** For tests: forgets what was posted again and which asks arrived in general words. */
    internal fun forgetPostingState() {
        reposted.clear()
        arrivedGeneral.clear()
        waiting.clear()
        answeredAt.clear()
        repostedLoaded = true
    }

    /**
     * The owner's choice to see details in notifications. On unless they turned it off: details are posted only while the phone is
     * unlocked and has a secure lock ([detailsNow]), so a locked phone, a stranger and a lock-screen glance never see them. The old
     * "answers" switch is not carried over.
     */
    @JvmStatic
    fun showDetails(c: Context): Boolean = c.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(SHOW_DETAILS, true)

    /**
     * The owner's choice to answer small asks from a locked phone ([lockAllowed]) and to see a burst of asks as one notice. On unless they
     * turned it off. It does nothing on a phone with no secure lock.
     */
    @JvmStatic
    fun lockAnswers(c: Context): Boolean = c.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(LOCK_ANSWERS, true)

    /** Stores the choice and re-posts the shown notices at once. */
    @JvmStatic
    fun setLockAnswers(c: Context, on: Boolean) {
        c.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putBoolean(LOCK_ANSWERS, on).apply()
        Alerts.refresh(c)
    }

    /**
     * Whether [card] may carry Decline and Allow once on a locked phone. Only a plain tool approval: HQ says R0 or R1 ([NoticeFacts.lockAllow]),
     * it loses nothing, came after no outside text, has nothing to read first, and is young. A helper's question never qualifies.
     */
    internal fun lockAllowed(c: Context, card: InboxCard, now: java.time.Instant = java.time.Instant.now()): Boolean =
        lockAnswers(c) && deviceSecure(c) && card.kind == CardKind.Approval && card.dialog == null && card.canAllow &&
            // HQ's word for the lock screen decides when it sent one; an older HQ keeps the rule the phone had.
            (card.reach?.let { it.at(ReachFacts.LOCK) == ReachFacts.ALLOW }
                ?: (card.notice?.lockAllow == true && !card.loses && !card.tainted && card.readFirst == null)) && wristFresh(card.createdAt, now)

    /** True while the phone is unlocked, whatever the details switch says. */
    @JvmStatic
    fun unlockedNow(c: Context): Boolean = c.getSystemService(KeyguardManager::class.java)?.isKeyguardLocked == false

    /** Whether a reminder's own words show on the lock screen. On unless the owner turned it off: they wrote it, and a reminder that says only "a reminder is due" is hard to act on. */
    @JvmStatic
    fun showReminderText(c: Context): Boolean = c.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(SHOW_REMINDER_TEXT, true)

    /**
     * Whether a chat reply's own words show in its notice, on the lock screen and on a paired watch too. On unless the owner turned it off:
     * the words are HQ's answer to what they typed, and a notice that says only "HQ answered" sends them into the app for every reply.
     * It never covers approvals or helper questions, which keep their own switch ([showDetails]).
     */
    @JvmStatic
    fun showReplyText(c: Context): Boolean = c.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(SHOW_REPLY_TEXT, true)

    /** Stores the choice. A reply notice already on the shade keeps its words until the next reply replaces it. */
    @JvmStatic
    fun setShowReplyText(c: Context, on: Boolean) {
        c.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putBoolean(SHOW_REPLY_TEXT, on).apply()
    }

    /** Stores the choice and re-posts the shown notices at once. */
    @JvmStatic
    fun setShowReminderText(c: Context, on: Boolean) {
        c.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putBoolean(SHOW_REMINDER_TEXT, on).apply()
        Alerts.refresh(c)
    }

    /** The owner's choice to have a watch show a short line about each ask and offer its small buttons. Off unless they turned it on. */
    @JvmStatic
    fun wristMode(c: Context): Boolean = c.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(WRIST_MODE, false)

    /** Stores the choice and re-posts the shown notices at once. */
    @JvmStatic
    fun setWristMode(c: Context, on: Boolean) {
        c.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putBoolean(WRIST_MODE, on).apply()
        Alerts.refresh(c)
    }

    /** Whether an ask made at [createdAt] (HQ's timestamp) is still young enough to be allowed from a watch. An unreadable time counts as old. */
    @JvmStatic
    fun wristFresh(createdAt: String?, now: java.time.Instant): Boolean {
        val made = try { java.time.Instant.parse(createdAt ?: return false) } catch (e: java.time.format.DateTimeParseException) { return false }
        val age = java.time.Duration.between(made, now).toMillis()
        return age in -60_000L..WRIST_APPROVE_MS
    }

    /** Stores the choice and re-posts every shown notice at once, so turning details off takes them off the shade. */
    @JvmStatic
    fun setShowDetails(c: Context, on: Boolean) {
        c.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putBoolean(SHOW_DETAILS, on).apply()
        Alerts.refresh(c)
    }

    /** True when the phone has a PIN, pattern or password; without one a swipe opens it, so details are never posted. */
    @JvmStatic
    fun deviceSecure(c: Context): Boolean = c.getSystemService(KeyguardManager::class.java)?.isDeviceSecure == true

    /** Rule 5: the switch is on, the phone has a secure lock and it is unlocked at this moment. */
    @JvmStatic
    fun detailsNow(c: Context): Boolean {
        val km = c.getSystemService(KeyguardManager::class.java) ?: return false
        return showDetails(c) && km.isDeviceSecure && !km.isKeyguardLocked
    }

    /**
     * Run once at the hub's start. An owner who already had a seen list is upgrading: details start off, and they get a
     * one-time note on the Notifications page. The old answers switch is dropped.
     */
    @JvmStatic
    fun migrate(c: Context) {
        val p = c.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        if (p.getBoolean(UPGRADE_CHECKED, false)) return
        // Details are on unless the owner turned them off, so the "now hidden" note is only for one who did.
        val hidden = p.contains(SHOW_DETAILS) && !p.getBoolean(SHOW_DETAILS, true)
        p.edit().putBoolean(UPGRADE_CHECKED, true).remove(OLD_ALLOW_ANSWERS).putBoolean(UPGRADER_NOTE, p.contains(SEEN) && hidden).apply()
    }

    /** True once for an upgrader: read by the Notifications page, which shows its card and then lets the note go. */
    internal fun upgraderNote(c: Context): Boolean {
        migrate(c)
        return c.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(UPGRADER_NOTE, false)
    }

    internal fun clearUpgraderNote(c: Context) {
        c.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putBoolean(UPGRADER_NOTE, false).apply()
    }

    /** True for an item the Inbox lists under "Needs you". */
    @JvmStatic
    fun needsYou(o: JSONObject): Boolean = example.hq.spike.ui.inbox.InboxSections.asks(example.hq.spike.ui.inbox.InboxWords.card(itemOf(o)))

    fun itemOf(o: JSONObject): InboxItem {
        val meta = o.optJSONObject("metadata")
        val extra = meta?.optJSONObject("extra")
        val acts = o.optJSONArray("actions")
        return InboxItem(
            o.getString("id"), o.optString("kind", ""), o.optString("title", ""), o.optString("description", ""), o.optString("state", ""),
            o.optString("created_at", ""), meta?.optString("link")?.ifBlank { null }, extra?.optString("source_task")?.ifBlank { null }, extra?.optString("val_kind")?.ifBlank { null },
            (0 until (acts?.length() ?: 0)).map { acts!!.getString(it) }, example.hq.spike.data.alertDialog(meta),
            // The call HQ read, so an approval's details are HQ's own plain words and a card that can be answered as it stands gets its buttons.
            approval = example.hq.spike.data.approvalFacts(meta),
            signInDevice = example.hq.spike.data.signInDevice(meta),
            chat = if (o.isNull("chat")) null else o.optString("chat", "").ifBlank { null },
            hasChat = o.has("chat"),
            chatTopic = example.hq.spike.data.TopicRef.from(o.optJSONObject("chat_topic")),
            notice = example.hq.spike.data.NoticeFacts.parse(o.optJSONObject("notice_words")),
            silenced = o.optBoolean("silenced", false),
            ask = example.hq.spike.data.AskFacts.parse(meta),
            reach = example.hq.spike.data.ReachFacts.parse(o.optJSONObject("reach")),
            section = o.optString("section", "").ifBlank { null },
        )
    }

    /**
     * Oldest first so the newest ends on top. Past [maxShown] what waits for the owner takes the places first, and one line stands for
     * the rest of it; updates left over join the folded updates. Returns the ids that got their own notice.
     */
    @JvmStatic
    @JvmOverloads
    fun post(c: Context, items: Map<String, JSONObject>, fresh: List<String>, maxShown: Int, replay: Boolean = false): List<String> {
        val nm = c.getSystemService(NotificationManager::class.java)
        // Or a handful of updates would push an approval, and its buttons, into the count.
        val ordered = if (fresh.size > maxShown) fresh.sortedBy { id -> items[id]?.let(::needsYou) == false } else fresh
        val shown = ordered.take(maxShown)
        val rest = ordered.drop(maxShown)
        val restUpdates = rest.count { id -> items[id]?.let { InboxWords.card(itemOf(it)).kind } == CardKind.Update }
        // Questions that waited while notifications were off come back in the default words; details need a live unlock.
        val details = !replay && detailsNow(c)
        var folded = restUpdates
        var postedUpdates = 0
        val own = mutableListOf<String>()
        var updatesLeft = updatesLeft(c)
        // A burst of asks carrying the watch's line makes a few notices and one folded line, not a buzz for each.
        var wristRoom = minOf(wristLeft(c), WRIST_BURST)
        var wristPosted = 0
        var wristFolded = 0
        appContext = c.applicationContext
        // A burst of plain asks while the phone is locked is one notice with a count, not one buzz each.
        val lockedBatch = if (details) emptyList<String>() else lockBatch(c, items, shown)
        if (lockedBatch.isNotEmpty()) postLockSummary(c, nm, lockedBatch.map { InboxWords.card(itemOf(items.getValue(it))) })
        for (id in shown.reversed()) {
            if (id in lockedBatch) continue
            val card = InboxWords.card(itemOf(items.getValue(id)))
            if (card.kind == CardKind.Update) {
                if (updatesLeft == 0) { folded++; continue }
                updatesLeft--
                postedUpdates++
            }
            val wording = if (card.kind == CardKind.Ask) null else wordingFor(c, card, details)
            if (wording == Wording.WRIST) {
                if (wristRoom == 0) { wristFolded++; continue }
                wristRoom--
                wristPosted++
            }
            // Remember a first notice that said little, so the notice can be posted again when it can say more.
            if (wording == Wording.GENERAL && card.kind != CardKind.Update) arrivedGeneral += id else arrivedGeneral -= id
            own += id
            nm.notify(notificationId(id), build(c, card, details, quiet = false))
            Counters.get(c).apply { bump(Counter.NoticePosted); if (ServerHq.isServer(card.id)) bump(Counter.NoticeServerTapped, 1) }
        }
        if (folded > 0) {
            // One line stands for every update folded since it went up, not only for the last handful.
            val prefs = c.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            val shownAlready = if (nm.activeNotifications.any { it.id == NoticeIds.UPDATES_FOLDED }) prefs.getInt(UPD_FOLDED, 0) else 0
            val total = shownAlready + folded
            prefs.edit().putInt(UPD_FOLDED, total).apply()
            val title = c.resources.getQuantityString(R.plurals.updates_folded, total, total.toString())
            nm.notify(NoticeIds.UPDATES_FOLDED, simple(c, UPDATES, title, c.getString(R.string.updates_folded_body), open(c)))
        }
        recordUpdates(c, postedUpdates)
        recordWrist(c, wristPosted)
        val more = rest.size - restUpdates + wristFolded
        if (more > 0) {
            nm.notify(NoticeIds.NEEDS_FOLDED, simple(c, NEEDS, c.getString(R.string.needs_folded, more.toString()), c.getString(R.string.needs_folded_body), open(c)))
        }
        return own
    }

    /**
     * The ids among [shown] that make one "N waiting" notice: the asks that need the owner (an approval or a helper's question, not an update, a
     * reminder or a question HQ asked, which have their own wording), when there are [LOCK_BATCH_AT] or more, the switch is on and the watch switch is off. Otherwise none.
     */
    internal fun lockBatch(c: Context, items: Map<String, JSONObject>, shown: List<String>): List<String> {
        // The watch switch has its own fold (three own notices, then one line), so a burst for a watch is left to it.
        if (!lockAnswers(c) || unlockedNow(c) || wristMode(c)) return emptyList()
        val waiting = shown.filter {
            val kind = InboxWords.card(itemOf(items.getValue(it))).kind
            kind == CardKind.Approval || kind == CardKind.HelperAsks || kind == CardKind.SandboxGrant
        }
        return if (waiting.size >= LOCK_BATCH_AT) waiting else emptyList()
    }

    /**
     * One notice for [cards]: how many wait, in fixed words, public on the lock screen because it holds a count and nothing else. When every
     * one may be allowed from a locked phone ([lockAllowed]) and all are on this phone's HQ, it carries Allow low risk, which HQ checks again
     * for each one. It goes by itself after half an hour, and when the phone is unlocked ([repost]).
     */
    internal fun postLockSummary(c: Context, nm: NotificationManager, cards: List<InboxCard>) {
        val allLow = cards.all { lockAllowed(c, it) && !ServerHq.isServer(it.id) && !ShownHq.isShown(it.id) }
        val b = Notification.Builder(c, NEEDS).setSmallIcon(HubService.statIcon(c))
            .setContentTitle(c.getString(R.string.notice_lock_waiting_title, cards.size.toString()))
            .setContentText(c.getString(if (allLow) R.string.notice_lock_waiting_low_body else R.string.needs_folded_body))
            .setContentIntent(open(c)).setAutoCancel(true).setTimeoutAfter(LOCK_BATCH_TIMEOUT_MS)
            .setCategory(Notification.CATEGORY_REMINDER).setVisibility(Notification.VISIBILITY_PUBLIC)
        val icon = Icon.createWithResource(c, HubService.statIcon(c))
        if (allLow) b.addAction(Notification.Action.Builder(icon, c.getString(R.string.notice_action_allow_low), AnswerReceiver.batchIntent(c, cards.map { it.id })).build())
        b.addAction(Notification.Action.Builder(icon, c.getString(R.string.notice_action_open), open(c)).build())
        nm.notify(NoticeIds.LOCK_BATCH, b.build())
    }

    /** Updates still allowed to have their own notice in this hour; past that they fold into one line. */
    internal fun updatesLeft(c: Context, now: Long = System.currentTimeMillis()): Int {
        val p = c.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        if (now - p.getLong(UPD_START, 0L) >= HOUR_MS) return UPDATES_PER_HOUR
        return (UPDATES_PER_HOUR - p.getInt(UPD_COUNT, 0)).coerceAtLeast(0)
    }

    /** Asks with the watch's line still allowed their own notice in this hour. */
    internal fun wristLeft(c: Context, now: Long = System.currentTimeMillis()): Int {
        val p = c.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        if (now - p.getLong(WRIST_START, 0L) >= HOUR_MS) return WRIST_PER_HOUR
        return (WRIST_PER_HOUR - p.getInt(WRIST_COUNT, 0)).coerceAtLeast(0)
    }

    private fun recordWrist(c: Context, posted: Int, now: Long = System.currentTimeMillis()) {
        if (posted <= 0) return
        val p = c.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val fresh = now - p.getLong(WRIST_START, 0L) >= HOUR_MS
        p.edit().putLong(WRIST_START, if (fresh) now else p.getLong(WRIST_START, now)).putInt(WRIST_COUNT, (if (fresh) 0 else p.getInt(WRIST_COUNT, 0)) + posted).apply()
    }

    private fun recordUpdates(c: Context, posted: Int, now: Long = System.currentTimeMillis()) {
        if (posted <= 0) return
        val p = c.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val fresh = now - p.getLong(UPD_START, 0L) >= HOUR_MS
        p.edit().putLong(UPD_START, if (fresh) now else p.getLong(UPD_START, now)).putInt(UPD_COUNT, (if (fresh) 0 else p.getInt(UPD_COUNT, 0)) + posted).apply()
    }

    /**
     * Posts [items] again over what is on the shade, without sound or pop-up: general words when the phone is locking
     * ([forceGeneral], since the keyguard may not read as locked yet) or details are off, details when rule 5 holds.
     * A notice the owner already swiped away, or one that now shows an answer's result, is left alone.
     */
    @JvmStatic
    fun repost(c: Context, items: Map<String, JSONObject>, forceGeneral: Boolean) {
        val nm = c.getSystemService(NotificationManager::class.java)
        val active = nm.activeNotifications.map { it.id }.toSet()
        val now = SystemClock.elapsedRealtime()
        val details = !forceGeneral && detailsNow(c)
        appContext = c.applicationContext
        // The "N waiting" notice is for a locked phone: once the owner is in, the asks are in Needs you.
        if (!forceGeneral && unlockedNow(c)) nm.cancel(NoticeIds.LOCK_BATCH)
        for ((id, item) in items) {
            val nid = notificationId(id)
            if (nid !in active || now - (answeredAt[id] ?: Long.MIN_VALUE / 2) <= RESULT_KEEP_MS) continue
            val card = InboxWords.card(itemOf(item))
            // A watch may keep the first notice and ignore a quiet update of the same id. A young ask that arrived in general words,
            // and can say more now, is therefore posted again under a new id with one alert, once; every later change is quiet.
            if (!forceGeneral && id in arrivedGeneral && card.kind != CardKind.Ask && card.kind != CardKind.Update &&
                wordingFor(c, card, details) != Wording.GENERAL && wristFresh(card.createdAt, java.time.Instant.now())
            ) {
                arrivedGeneral -= id
                nm.cancel(nid)
                reposted += id
                saveReposted(c)
                nm.notify(notificationId(id), build(c, card, details, quiet = false))
                continue
            }
            nm.notify(nid, build(c, card, details, quiet = true))
        }
    }

    /** An item answered somewhere else (a terminal, Telegram, the web) should not stay on the shade. */
    @JvmStatic
    fun cancelGone(c: Context, seen: List<String>, current: Set<String>) {
        val nm = c.getSystemService(NotificationManager::class.java)
        val now = SystemClock.elapsedRealtime()
        // An item answered from its notification is no longer pending, but the card that says what happened must stay its few seconds.
        seen.filter { it !in current && now - (answeredAt[it] ?: Long.MIN_VALUE / 2) > RESULT_KEEP_MS }.forEach {
            nm.cancel(notificationId(it))
            arrivedGeneral -= it
            if (reposted.remove(it)) saveReposted(c)
        }
    }

    /** How many questions wait in each list of the alert loop (this phone's HQ, the server's), as last read. */
    private val waiting = java.util.concurrent.ConcurrentHashMap<String, Int>()

    /**
     * [list] now holds [count] questions for the owner. "N more need you" and "N waiting" stand for several questions, so no single
     * answer takes them down: they go when the last question in every list is gone. [lists] is how many lists there are to hear from.
     */
    @JvmStatic
    fun waitingNow(c: Context, list: String, count: Int, lists: Int) {
        val before = waiting.put(list, count)
        if (before == count || waiting.size < lists || waiting.values.any { it > 0 }) return
        val nm = c.getSystemService(NotificationManager::class.java)
        nm.cancel(NoticeIds.NEEDS_FOLDED)
        // The answer to "Allow low risk" is shown under the same number for a few seconds.
        if (SystemClock.elapsedRealtime() - (answeredAt[AnswerReceiver.BATCH] ?: Long.MIN_VALUE / 2) > RESULT_KEEP_MS) nm.cancel(NoticeIds.LOCK_BATCH)
    }

    /** The list of a server HQ the phone signed out of (or in to again) says nothing any more. */
    @JvmStatic
    fun forgetWaiting(list: String) {
        waiting.remove(list)
    }

    /** Records that [id] was just answered from its notification, so the sweep leaves the card that replaced the question alone. */
    internal fun answeredNow(id: String) {
        answeredAt[id] = SystemClock.elapsedRealtime()
    }

    /** Taps open what the notification is about: the helper for a helper's question, else the Inbox item; the Inbox when it is about nothing in particular. */
    internal fun open(c: Context, link: String = "hq://inbox", counted: Boolean = false, shown: Boolean = false): PendingIntent {
        val intent = Intent(c, ShellActivity::class.java).setData(Uri.parse(link)).putExtra(Links.EXTRA, link).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        // The tap is counted by the shell, only for an "HQ answered" notice this app posted.
        if (counted) intent.putExtra(EXTRA_NOTICE_TAP, true)
        // A notice from the device whose HQ is shown turns the app to that HQ. It has its own request code, so it does not share the other's extras.
        if (shown) intent.putExtra(LinkActivity.OUTSIDE, true)
        return PendingIntent.getActivity(c, (if (shown) "shown:$link" else link).hashCode(), intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
    }

    /** What a tap on [card] opens: for a question from the server HQ, that HQ's own web app, since this phone's pages do not know its helpers. */
    internal fun tapFor(c: Context, card: InboxCard): PendingIntent = if (ServerHq.isServer(card.id)) openServer(c) else open(c, linkFor(card), counted = true, shown = ShownHq.isShown(card.id))

    /** The server HQ's notifications page in the browser, or this app's Inbox when no server is kept. */
    internal fun openServer(c: Context): PendingIntent {
        val address = ServerHq.address(c) ?: return open(c)
        val intent = Intent(Intent.ACTION_VIEW, Uri.parse("$address/notifications")).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        return PendingIntent.getActivity(c, address.hashCode(), intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
    }

    /** One notice when the server HQ signs this phone out (Settings, Devices there, or Sign out everywhere): its questions stop arriving here. It names no address. */
    @JvmStatic
    fun serverSignedOut(c: Context) {
        c.getSystemService(NotificationManager::class.java).notify(
            NoticeIds.SERVER_SIGNED_OUT,
            simple(c, NEEDS, c.getString(R.string.notice_server_signed_out_title), c.getString(R.string.notice_server_signed_out_body), open(c)),
        )
    }

    internal fun linkFor(card: InboxCard): String =
        if (card.sourceTask == InboxWords.SENT_SOURCE) "hq://web/send" else card.chat?.takeIf { it.isNotBlank() }?.let { "hq://chat/$it" } ?: "hq://chat"

    /** The words a lock screen shows when the owner hides sensitive content; every notice carries them, whatever else it says. */
    internal fun publicVersion(c: Context, channel: String): Notification {
        val words = NoticeWords.publicWords(c, channel == NEEDS)
        return Notification.Builder(c, channel).setSmallIcon(HubService.statIcon(c)).setContentTitle(words.title).setContentText(words.body).build()
    }

    /** [ownWords]: the title is words the owner wrote (a reminder), so it may show on the lock screen like [build] allows for a reminder. */
    internal fun simpleNotice(c: Context, channel: String, title: String, body: String, tap: PendingIntent, ownWords: Boolean = false): Notification = simple(c, channel, title, body, tap, ownWords)

    private fun simple(c: Context, channel: String, title: String, body: String, tap: PendingIntent, ownWords: Boolean = false): Notification =
        Notification.Builder(c, channel).setSmallIcon(HubService.statIcon(c)).setContentTitle(title).setContentText(body)
            .setStyle(Notification.BigTextStyle().bigText(body)).setContentIntent(tap).setAutoCancel(true)
            .setVisibility(if (ownWords) Notification.VISIBILITY_PUBLIC else Notification.VISIBILITY_PRIVATE).setPublicVersion(publicVersion(c, channel)).build()

    /**
     * A chat reply's notice with HQ's own words: [body] is the short line a watch and the collapsed shade show, [expanded] the longer text
     * the shade opens to. Public on the lock screen, so the words are there without unlocking; a message category, so a watch treats it as one.
     */
    internal fun replyNotice(c: Context, channel: String, title: String, body: String, expanded: String, tap: PendingIntent): Notification =
        Notification.Builder(c, channel).setSmallIcon(HubService.statIcon(c)).setContentTitle(title).setContentText(body)
            .setStyle(Notification.BigTextStyle().bigText(expanded)).setContentIntent(tap).setAutoCancel(true)
            .setCategory(Notification.CATEGORY_MESSAGE).setVisibility(Notification.VISIBILITY_PUBLIC).build()

    /** How much a notice says: the general words, the watch's one line, or the request's own details. */
    internal enum class Wording { GENERAL, WRIST, DETAIL }

    /** What [build] says for [card] now: details when allowed and the phone is open; else the watch's line when the owner turned that on; else general. */
    internal fun wordingFor(c: Context, card: InboxCard, details: Boolean): Wording = when {
        details -> Wording.DETAIL
        card.kind != CardKind.Update && wristMode(c) && NoticeWords.wrist(c, card) != null -> Wording.WRIST
        else -> Wording.GENERAL
    }

    internal fun build(c: Context, card: InboxCard, details: Boolean, quiet: Boolean): Notification {
        // HQ's own question has its own words and buttons: the owner's pick or typed reply goes straight to the ask.
        if (card.kind == CardKind.Ask) return buildAsk(c, card, quiet)
        val needs = card.kind != CardKind.Update
        // Details when the owner allowed them and the phone is open; else the watch's line when they turned that on; else the general words.
        val wristWords = if (!details && needs && wristMode(c)) NoticeWords.wrist(c, card) else null
        // A plain low-risk approval keeps its kind and risk on a locked phone, with Decline and Allow once: nothing but HQ's fixed words.
        val lockable = needs && !details && wristWords == null && lockAllowed(c, card)
        val words = when {
            details -> NoticeWords.detail(c, card)
            wristWords != null -> wristWords
            else -> NoticeWords.general(c, card)
        }
        val channel = if (needs) NEEDS else UPDATES
        val b = Notification.Builder(c, channel).setSmallIcon(HubService.statIcon(c)).setContentTitle(words.title).setContentText(words.body)
            .setStyle(Notification.BigTextStyle().bigText(words.body)).setContentIntent(tapFor(c, card)).setAutoCancel(true).setOnlyAlertOnce(quiet)
            .setCategory(if (needs) Notification.CATEGORY_REMINDER else Notification.CATEGORY_STATUS)
            // A reminder's words reach the lock screen when the owner allows it; the public version stays the general one.
            .setVisibility(if ((card.kind == CardKind.Reminder && showReminderText(c)) || lockable) Notification.VISIBILITY_PUBLIC else Notification.VISIBILITY_PRIVATE)
            .setPublicVersion(publicVersion(c, channel))
        // A notice in general words says why, so the owner need not guess; a reminder and a sign-in are worded by their own rules.
        if (needs && !details && wristWords == null && !lockable && card.kind != CardKind.Reminder && card.kind != CardKind.SignIn) {
            b.setSubText(NoticeWords.whyWords(c, NoticeWords.why(showDetails(c), deviceSecure(c))))
        }
        // Which topic asks is part of the details, so it shows only with them.
        if (details) card.topic?.let { b.setSubText(it.name) }
        if (needs) (if (wristWords != null) wristActions(c, card) else if (lockable) lockActions(c, card) else actions(c, card, details)).forEach { b.addAction(it) }
        return b.build()
    }

    /**
     * A question HQ asked. Its title and context show like a reply's words, under the same switch (HQ's own words, public on the lock
     * screen); with that off, general words. The watch's switch gives the plain one-line form. Buttons: see [askActions].
     */
    private fun buildAsk(c: Context, card: InboxCard, quiet: Boolean): Notification {
        card.ask?.signIn?.let { return buildSignIn(c, card, it, quiet) }
        // Words shaped like a key or a password never go on the lock screen, whatever the switch says.
        val secret = holdsSecret(card)
        val showText = showReplyText(c) && !secret
        val wrist = wristMode(c) && !secret
        val words = NoticeWords.ask(c, card, showText, wrist)
        return Notification.Builder(c, NEEDS).setSmallIcon(HubService.statIcon(c)).setContentTitle(words.title).setContentText(words.body)
            .setStyle(Notification.BigTextStyle().bigText(words.body)).setContentIntent(tapFor(c, card)).setAutoCancel(true).setOnlyAlertOnce(quiet)
            .setCategory(Notification.CATEGORY_MESSAGE)
            .setVisibility(if (showText || wrist) Notification.VISIBILITY_PUBLIC else Notification.VISIBILITY_PRIVATE)
            .setPublicVersion(publicVersion(c, NEEDS))
            .also { b -> askActions(c, card, showText, wrist).forEach { b.addAction(it) } }
            // A reminder says so, in fixed words: HQ is still waiting, and the last one says it is the last.
            .also { b -> card.ask?.nudgeTry?.let { b.setSubText(c.getString(if (card.ask.nudgeLast) R.string.ask_notice_last else R.string.ask_notice_again)) } }
            .build()
    }

    /**
     * A sign-in HQ is driving that waits for this phone. The number is drawn large, on the unlocked phone only: a locked screen gets
     * the general words whatever the owner's switches say, and a notice with a number stays off the watch. Its buttons ask the page
     * again or give up, and both want the unlock. Neither approves anything: that happens in the authenticator app.
     */
    private fun buildSignIn(c: Context, card: InboxCard, signIn: AskSignIn, quiet: Boolean): Notification {
        val words = NoticeWords.signIn(c, card, signIn)
        val b = Notification.Builder(c, NEEDS).setSmallIcon(HubService.statIcon(c)).setContentTitle(words.title).setContentText(words.body)
            .setContentIntent(tapFor(c, card)).setAutoCancel(true).setOnlyAlertOnce(quiet).setCategory(Notification.CATEGORY_MESSAGE)
            .setVisibility(Notification.VISIBILITY_PRIVATE).setPublicVersion(publicVersion(c, NEEDS))
        val number = signIn.number
        if (number == null) {
            b.setStyle(Notification.BigTextStyle().bigText(words.body))
        } else {
            val large = RemoteViews(c.packageName, R.layout.notice_sign_in)
            large.setTextViewText(R.id.notice_sign_in_number, number)
            large.setTextViewText(R.id.notice_sign_in_title, c.getString(R.string.sign_in_notice_site, signIn.site))
            large.setTextViewText(R.id.notice_sign_in_body, words.body)
            b.setStyle(Notification.DecoratedCustomViewStyle()).setCustomContentView(large).setCustomBigContentView(large).setLocalOnly(true)
        }
        card.ask?.quick?.let { quick ->
            val icon = Icon.createWithResource(c, HubService.statIcon(c))
            quick.options.take(ASK_QUICK_BUTTONS).forEach { o ->
                b.addAction(
                    Notification.Action.Builder(icon, NoticeWords.buttonLabel(o.label), AnswerReceiver.askIntent(c, card, quick.questionId, o.id))
                        .unlockFirst(true).build(),
                )
            }
        }
        return b.build()
    }

    /** Whether the words a question would put on the lock screen hold something shaped like a key or a password. */
    private fun holdsSecret(card: InboxCard): Boolean = card.ask?.let { a ->
        val words = listOf(a.title, a.context) + a.questions.flatMap { q -> listOf(q.header, q.question) + q.options.map { it.label } }
        words.any { !it.isNullOrBlank() && SecretGuard.find(it) != null }
    } ?: false

    /**
     * At most three buttons (the shade shows no more): HQ's top two options when HQ sent a quick answer (one question, one pick, low
     * risk), then Other as an inline reply for a one-question ask. A bigger ask, or one whose words are hidden, offers Open alone. On
     * a watch, Other would only open the phone, so Open stands in its place. On a locked phone Other asks for the unlock first, and so do
     * the options when the owner turned lock-screen answers off.
     */
    internal fun askActions(c: Context, card: InboxCard, showText: Boolean, wrist: Boolean): List<Notification.Action> {
        val ask = card.ask ?: return listOf(openAction(c, card))
        val out = mutableListOf<Notification.Action>()
        val icon = Icon.createWithResource(c, HubService.statIcon(c))
        val quick = ask.quick
        if (quick != null && (ask.risk == "R0" || ask.risk == "R1") && (showText || wrist)) {
            quick.options.take(ASK_QUICK_BUTTONS).forEach { o ->
                // The owner's lock-screen switch, or the watch's, is what lets a locked phone pick an option; without either the phone asks to be unlocked.
                out += Notification.Action.Builder(icon, NoticeWords.buttonLabel(o.label), AnswerReceiver.askIntent(c, card, quick.questionId, o.id))
                    .unlockFirst(!wrist && !lockAnswers(c)).build()
            }
        }
        val one = ask.questions.singleOrNull()
        if (one != null && showText && !wrist) {
            val input = android.app.RemoteInput.Builder(AnswerReceiver.KEY_ASK_OTHER).setLabel(c.getString(R.string.ask_other_placeholder)).build()
            out += Notification.Action.Builder(icon, c.getString(R.string.ask_notice_other), AnswerReceiver.askOtherIntent(c, card, one.id)).addRemoteInput(input)
                // Typed words reach a helper as the owner's own, so they are never taken from a locked phone.
                .unlockFirst(true).build()
        } else if (out.size < ASK_MAX_BUTTONS) {
            out += openAction(c, card)
        }
        return out.take(ASK_MAX_BUTTONS)
    }

    private fun Notification.Action.Builder.unlockFirst(ask: Boolean): Notification.Action.Builder =
        apply { if (ask && Build.VERSION.SDK_INT >= SDK_AUTH_ACTION) setAuthenticationRequired(true) }

    private fun openAction(c: Context, card: InboxCard): Notification.Action =
        Notification.Action.Builder(Icon.createWithResource(c, HubService.statIcon(c)), c.getString(R.string.notice_action_open), tapFor(c, card)).build()

    /** Which buttons a notice gets: Decline, Allow once, Open in that order only under rule 5 on Android 12+ and never for a losing request; else Open alone. */
    private fun actions(c: Context, card: InboxCard, details: Boolean): List<Notification.Action> {
        val icon = Icon.createWithResource(c, HubService.statIcon(c))
        val out = mutableListOf<Notification.Action>()
        // Done and Snooze change nothing the owner would regret, so they need neither details nor an unlock.
        if (card.kind == CardKind.Reminder) {
            out += Notification.Action.Builder(icon, c.getString(R.string.notice_action_done), AnswerReceiver.intent(c, card, "done")).build()
            out += Notification.Action.Builder(icon, c.getString(R.string.notice_action_snooze_hour), AnswerReceiver.intent(c, card, "snooze")).build()
            out += Notification.Action.Builder(icon, c.getString(R.string.notice_action_open), tapFor(c, card)).build()
            return out
        }
        // Sandbox-grants notifications do not carry an R0/R1 vs R2 risk class, so conservatively open the app.
        // A security change (R3) is decided in the app, never from the shade.
        // When HQ judged this approval, its word for the shade decides the buttons (it names the whole request in the notice, so a delete may be allowed here);
        // an older HQ keeps the phone's own rule.
        val reach = card.reach
        val buttons = details && Build.VERSION.SDK_INT >= SDK_AUTH_ACTION && card.kind != CardKind.SandboxGrant &&
            (if (reach != null) reach.at(ReachFacts.SHADE) != ReachFacts.OPEN else !NoticeWords.losing(card) && card.notice?.tier != "R3")
        if (buttons) {
            val answerable = reach != null || card.dialog != null || card.canAllow
            val allowHere = if (reach != null) reach.at(ReachFacts.SHADE) == ReachFacts.ALLOW else card.canAllow
            // The server answers the dialog it read: Allow once only when it named a yes-once answer, Decline always.
            if (answerable) out += Notification.Action.Builder(icon, c.getString(R.string.notice_action_decline), AnswerReceiver.intent(c, card, "reject", shade = reach != null)).build()
            if (allowHere) out += Notification.Action.Builder(icon, c.getString(R.string.notice_action_allow_once), AnswerReceiver.intent(c, card, "approve", shade = reach != null)).setAuthenticationRequired(true).build()
        }
        out += Notification.Action.Builder(icon, c.getString(R.string.notice_action_open), tapFor(c, card)).build()
        return out
    }

    /**
     * The buttons of a notice on a locked phone, only for a card that passed [lockAllowed]: Decline, Allow once, Open. They need no unlock, because
     * the owner's switch says this phone may answer small asks from the lock screen; HQ refuses the answer unless it is still R0 or R1 and young.
     */
    private fun lockActions(c: Context, card: InboxCard): List<Notification.Action> {
        val icon = Icon.createWithResource(c, HubService.statIcon(c))
        return listOf(
            Notification.Action.Builder(icon, c.getString(R.string.notice_action_decline), AnswerReceiver.intent(c, card, "reject", lock = true)).build(),
            Notification.Action.Builder(icon, c.getString(R.string.notice_action_allow_once), AnswerReceiver.intent(c, card, "approve", lock = true)).build(),
            openAction(c, card),
        )
    }

    /**
     * The buttons of a notice that carries the watch's line. Decline is offered on any approval or helper question, since saying no
     * costs nothing. Allow once only when HQ says this ask may be allowed from a wrist (its low tiers, nothing to read first), the ask
     * is young, and the card can be answered as it stands; it needs no unlock, because the owner turned the watch on for exactly this.
     * Bigger asks get Open alone, to be decided on the phone.
     */
    private fun wristActions(c: Context, card: InboxCard): List<Notification.Action> {
        val icon = Icon.createWithResource(c, HubService.statIcon(c))
        val out = mutableListOf<Notification.Action>()
        val askable = card.dialog != null || card.kind == CardKind.Approval
        if (askable) out += Notification.Action.Builder(icon, c.getString(R.string.notice_action_decline), AnswerReceiver.intent(c, card, "reject", wrist = true)).build()
        val allowed = (card.reach?.let { it.at(ReachFacts.WRIST) == ReachFacts.ALLOW }
            ?: (card.notice?.wristApprove == true && (card.dialog != null || card.canAllow) && !NoticeWords.losing(card))) &&
            wristFresh(card.createdAt, java.time.Instant.now())
        if (allowed) out += Notification.Action.Builder(icon, c.getString(R.string.notice_action_allow_once), AnswerReceiver.intent(c, card, "approve", wrist = true)).build()
        out += Notification.Action.Builder(icon, c.getString(R.string.notice_action_open), tapFor(c, card)).build()
        return out
    }
}
