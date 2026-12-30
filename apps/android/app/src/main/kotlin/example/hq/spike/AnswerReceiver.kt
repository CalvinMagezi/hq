package example.hq.spike

import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.RemoteInput
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.SystemClock
import example.hq.spike.data.AskLine
import example.hq.spike.data.ChatConnection
import example.hq.spike.data.HqClient
import example.hq.spike.share.FollowedShare
import example.hq.spike.ui.inbox.AskDrafts
import example.hq.spike.ui.inbox.CardKind
import example.hq.spike.ui.helpers.AnswerCheck
import example.hq.spike.ui.helpers.AnswerWords
import example.hq.spike.ui.helpers.HelperWords
import example.hq.spike.ui.shell.Words
import example.hq.spike.ui.inbox.InboxCard
import java.net.URL
import java.time.LocalTime
import kotlinx.coroutines.runBlocking
import org.json.JSONArray
import org.json.JSONObject

/**
 * The answer given from a notification's button, sent to the HQ that asked (the one on this phone, the owner's server
 * HQ for an id that carries [ServerHq.ID_PREFIX], or the shown device's for [ShownHq.ID_PREFIX]). A helper at a prompt gets its key first (Enter to allow, Esc to
 * decline), then HQ records the answer. The notification is replaced by one that says what happened, and goes after a few
 * seconds; if HQ did not answer it says so and offers Try again. Nothing is queued.
 */
class AnswerReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val id = intent.getStringExtra(ID) ?: return
        val answer = intent.getStringExtra(ANSWER) ?: return
        val session = intent.getStringExtra(SESSION)
        // A sample from Settings: it says what was tapped and sends nothing anywhere.
        if (AlertPoster.isTest(id)) {
            AlertPoster.testAnswered(context, id, answer)
            return
        }
        // "Allow low risk" on the one "N waiting" notice of a locked phone: HQ checks every card again before allowing it.
        if (answer == BATCH) {
            answerBatch(context, intent)
            return
        }
        val kind = intent.getStringExtra(KIND)
        // A question HQ asked goes straight to the ask, with the owner's pick or the words typed into the notice; it needs no details switch.
        if (kind == CardKind.Ask.name) {
            answerAsk(context, intent, id)
            return
        }
        val dialog = intent.getBooleanExtra(DIALOG, false)
        val title = intent.getStringExtra(TITLE).orEmpty()
        val excerpt = intent.getStringExtra(EXCERPT).orEmpty().lines()
        val reminder = kind == CardKind.Reminder.name
        // The watch's buttons were built under the owner's watch switch; a card that outlived that switch is held to the old rule.
        val wrist = intent.getBooleanExtra(WRIST, false) && AlertPoster.wristMode(context)
        // The lock screen's buttons were built under the owner's lock-screen switch and a secure lock; a card that outlived either is held to the old rule.
        // Only a plain tool approval is ever answered this way, so a helper's question or anything else that carries the extra is dropped.
        val lock = intent.getBooleanExtra(LOCK, false) && AlertPoster.lockAnswers(context) && AlertPoster.deviceSecure(context) &&
            kind == CardKind.Approval.name && !intent.getBooleanExtra(DIALOG, false)
        // A card posted before the owner turned details off, or before the phone locked, may still carry its buttons: nothing is sent for it.
        // A reminder's Done and Snooze are not held to that: they ask for nothing the owner would regret.
        if (!reminder && !wrist && !lock && !AlertPoster.detailsNow(context)) {
            Alerts.refresh(context)
            return
        }
        // Allowing from a wrist or a locked phone only while the ask is young; an old one is decided on the phone. Declining is never held back.
        if ((wrist || lock) && answer == "approve" && !AlertPoster.wristFresh(intent.getStringExtra(ASKED), java.time.Instant.now())) {
            context.getSystemService(NotificationManager::class.java).notify(
                AlertPoster.notificationId(id),
                say(context, AnswerWords.Say(context.getString(R.string.notice_wrist_old_title), context.getString(R.string.notice_wrist_old_body)), null, stays = true),
            )
            return
        }
        // A question from the server HQ is answered there, under the id the server uses for it.
        val itemId = ShownHq.rawId(ServerHq.rawId(id))
        // A second tap before the card has changed would send the same key twice.
        if (!inFlight.add(id)) return
        val pending = goAsync()
        val w = Words.of(context)
        val deadline = SystemClock.elapsedRealtime() + DEADLINE_MS
        val nm = context.getSystemService(NotificationManager::class.java)
        val nid = AlertPoster.notificationId(id)
        AlertPoster.answeredNow(id)
        Thread {
            var keySent = false
            try {
                // The tap changes the asking card at once, with no buttons.
                nm.notify(nid, say(context, AnswerWords.sending(w), null))
                // Read here, off the main thread: a token is opened with the Keystore key.
                val target = Hq.of(context, id)
                if (target == null) {
                    nm.notify(nid, say(context, noTarget(context, id), null, stays = true))
                    return@Thread
                }
                if (reminder) {
                    val body = JSONObject().put("action", answer)
                    if (answer == "snooze") body.put("minutes", SNOOZE_MINUTES)
                    when (val status = postStatus("/api/notifications/$itemId/action", body, target, deadline)) {
                        in 200..299 -> nm.notify(nid, say(context, AnswerWords.Say(context.getString(if (answer == "done") R.string.notice_reminder_done else R.string.notice_reminder_snoozed), null), null))
                        409 -> nm.notify(nid, say(context, AnswerWords.alreadyAnswered(w), null))
                        else -> throw java.io.IOException("status $status")
                    }
                    return@Thread
                }
                if (dialog) {
                    // The server answers the dialog it read and refuses one that moved on, so nothing is read or typed here. A retry
                    // after a timeout is safe: the first answer claimed the dialog, so a second one is refused, never sent twice.
                    val choice = if (answer == "approve") "approve" else "decline"
                    val status = postStatus("/api/notifications/$itemId/answer", JSONObject().put("choice", choice), target, deadline)
                    val at = example.hq.spike.ui.shell.PhoneClock.also { it.read(context) }.time(LocalTime.now())
                    when (status) {
                        in 200..299 -> nm.notify(nid, say(context, AnswerWords.answered(w, true, answer == "approve", AnswerWords.asker(title), at), null))
                        409 -> nm.notify(nid, say(context, AnswerWords.movedOn(w), null))
                        else -> throw java.io.IOException("status $status")
                    }
                    return@Thread
                }
                // An answer given elsewhere stands: the server would take a second one over it. A check that cannot be made lets this one go.
                if (answeredElsewhere(itemId, target, deadline)) {
                    nm.notify(nid, say(context, AnswerWords.alreadyAnswered(w), null))
                    return@Thread
                }
                if (kind == CardKind.HelperAsks.name && session != null) {
                    val key = if (answer == "approve") "enter" else "esc"
                    // The key goes in only if the helper's live screen still shows the dialog this notification quoted.
                    val screen = JSONObject(get("/api/harness-sessions/$session/screen?lines=$CHECK_LINES", target, deadline))
                    val lines = screen.optJSONArray("lines")?.let { a -> (0 until a.length()).map { a.optString(it) } }.orEmpty()
                    val check = HelperWords.checkAnswer(HelperWords.blocked(excerpt), lines, key, screen.optString("source") == "live")
                    if (check != AnswerCheck.Ok) {
                        nm.notify(nid, say(context, AnswerWords.Say("Not sent", HelperWords.checkWords(w, check)), null, stays = true))
                        return@Thread
                    }
                    // Counted as sent once the request has gone out: an answer that then timed out may still have reached the helper, and a retry would press the key again.
                    post("/api/harness-sessions/$session/send", JSONObject().put("keys", JSONArray().put(key)), target, deadline) { keySent = true }
                }
                // From the lock screen HQ checks again that this is still a small, young, plain approval (403 when not).
                // `from` names where the answer came from so HQ checks it against what that place was offered. The shade and the watch name
                // themselves only for an approval HQ judged (older HQs do not know the word).
                val place = if (lock) "lock" else intent.getStringExtra(FROM)
                post("/api/notifications/$itemId/action", JSONObject().put("action", answer).also { if (place != null) it.put("from", place) }, target, deadline)
                val at = example.hq.spike.ui.shell.PhoneClock.also { it.read(context) }.time(LocalTime.now())
                val helper = kind == CardKind.HelperAsks.name && session != null
                nm.notify(nid, say(context, AnswerWords.answered(w, helper, answer == "approve", AnswerWords.asker(title), at), null))
            } catch (e: Exception) {
                // Once the key is in, a retry must not send it again: it would land on whatever the helper asks next.
                if (keySent) nm.notify(nid, say(context, AnswerWords.sentNotRecorded(w), null, stays = true))
                // HQ said this one needs a look at the phone: that is not a failure to try again, it is Open.
                else if ((lock || intent.getStringExtra(FROM) != null) && answer == "approve" && e.message == "status 403") nm.notify(nid, say(context, AnswerWords.Say(context.getString(R.string.notice_lock_look_title), context.getString(R.string.notice_lock_look_body)), null, stays = true))
                else nm.notify(nid, say(context, failure(context, e), intent))
            } finally {
                AlertPoster.answeredNow(id)
                inFlight.remove(id)
                pending.finish()
            }
        }.start()
    }

    /**
     * Allow low risk from the "N waiting" notice of a locked phone. The ids are this phone's HQ's own; HQ answers each by the ordinary approve after
     * checking again that it is a small, young, plain approval, and leaves the rest waiting. The notice says how many were allowed and how many wait.
     */
    private fun answerBatch(context: Context, intent: Intent) {
        if (!AlertPoster.lockAnswers(context) || !AlertPoster.deviceSecure(context)) {
            Alerts.refresh(context)
            return
        }
        val ids = intent.getStringArrayExtra(IDS)?.toList().orEmpty().filter { !ServerHq.isServer(it) && !ShownHq.isShown(it) }.take(example.hq.spike.ui.inbox.BatchApprove.MAX)
        if (ids.isEmpty() || !inFlight.add(BATCH)) return
        val pending = goAsync()
        val w = Words.of(context)
        val deadline = SystemClock.elapsedRealtime() + DEADLINE_MS
        val nm = context.getSystemService(NotificationManager::class.java)
        AlertPoster.answeredNow(BATCH)
        Thread {
            try {
                nm.notify(NoticeIds.LOCK_BATCH, say(context, AnswerWords.sending(w), null))
                val target = Hq.of(context, ids.first())
                if (target == null) {
                    nm.notify(NoticeIds.LOCK_BATCH, say(context, AnswerWords.Say("Not sent", "This phone is no longer signed in to your server HQ."), null, stays = true))
                    return@Thread
                }
                val body = JSONObject().put("ids", JSONArray(ids.map { ServerHq.rawId(it) })).put("from", "lock")
                val (status, reply) = postStatusBody("/api/notifications/approve-low-risk", body, target, deadline)
                if (status !in 200..299) throw java.io.IOException("status $status")
                val out = JSONObject(reply)
                val allowed = out.optJSONArray("approved")?.length() ?: 0
                val left = out.optJSONArray("skipped")?.length() ?: 0
                val words = AnswerWords.Say(context.getString(R.string.notice_lock_batch_done_title, allowed.toString()), if (left > 0) context.getString(R.string.notice_lock_batch_done_left, left.toString()) else null)
                nm.notify(NoticeIds.LOCK_BATCH, say(context, words, null, stays = left > 0))
            } catch (e: Exception) {
                nm.notify(NoticeIds.LOCK_BATCH, say(context, failure(context, e), null, stays = true))
            } finally {
                AlertPoster.answeredNow(BATCH)
                inFlight.remove(BATCH)
                pending.finish()
            }
        }.start()
    }

    /**
     * Answers a question HQ asked from its notice: [ASK_OPTION] is a button's pick, otherwise the words typed into the inline reply
     * are Other. Sent as `{question: {options, other}}` to the ask; 409 means it was answered or lapsed first. A typed reply cannot be
     * retried from the notice (the words are not kept), so a failure says to open HQ.
     */
    private fun answerAsk(context: Context, intent: Intent, id: String) {
        val askId = intent.getStringExtra(ASK_ID)?.takeIf { it.isNotBlank() } ?: return
        val question = intent.getStringExtra(ASK_QUESTION)?.takeIf { it.isNotBlank() } ?: return
        val option = intent.getStringExtra(ASK_OPTION)
        val typed = RemoteInput.getResultsFromIntent(intent)?.getCharSequence(KEY_ASK_OTHER)?.toString()
        val answers = if (option != null) AskDrafts.quickAnswers(question, option) else AskDrafts.otherAnswers(question, typed.orEmpty()) ?: return
        if (!inFlight.add(id)) return
        val pending = goAsync()
        val w = Words.of(context)
        val deadline = SystemClock.elapsedRealtime() + DEADLINE_MS
        val nm = context.getSystemService(NotificationManager::class.java)
        val nid = AlertPoster.notificationId(id)
        AlertPoster.answeredNow(id)
        Thread {
            try {
                nm.notify(nid, say(context, AnswerWords.sending(w), null))
                val target = Hq.of(context, id)
                if (target == null) {
                    nm.notify(nid, say(context, noTarget(context, id), null, stays = true))
                    return@Thread
                }
                val (status, reply) = postStatusBody("/api/asks/" + java.net.URLEncoder.encode(askId, "UTF-8") + "/answer", JSONObject().put("answers", answers), target, deadline)
                when (status) {
                    in 200..299 -> {
                        // An answer that sets work going carries a sentence for the chat. It goes once, from here, because no card is open to send it.
                        // A server HQ has its own chat that this phone is not connected to, so its sentence is not sent from here.
                        val line = AskLine.parse(reply)
                        val sent = if (ServerHq.isServer(id)) {
                            if (line.refused != null) AskLine.Sent.Refused else if (line.toSend != null) AskLine.Sent.NotSent else AskLine.Sent.Nothing
                        } else if (ShownHq.isShown(id)) {
                            runBlocking { sayThere(target, askId, line) }
                        } else {
                            runBlocking { AskLine.deliver(context, askId, line) }
                        }
                        val said = AnswerWords.askSaid(sent, line.refused, context.getString(R.string.ask_notice_sent_title), context.getString(R.string.ask_notice_sent_body), context.getString(R.string.ask_notice_line_not_sent_body))
                        nm.notify(nid, say(context, said, null, stays = sent == AskLine.Sent.Refused || sent == AskLine.Sent.NotSent))
                    }
                    409 -> nm.notify(nid, say(context, AnswerWords.alreadyAnswered(w), null))
                    else -> throw java.io.IOException("ask answer refused")
                }
            } catch (e: Exception) {
                // Typed words are not kept anywhere else, so the notice holds them until the owner is done with them.
                val body = listOfNotNull(
                    context.getString(R.string.ask_notice_not_sent_body),
                    typed?.trim()?.takeIf { option == null && it.isNotEmpty() }?.let { context.getString(R.string.ask_notice_you_wrote, it) },
                ).joinToString("\n")
                nm.notify(nid, say(context, AnswerWords.Say(context.getString(R.string.fail_send_answer_title), body), null, stays = true))
            } finally {
                AlertPoster.answeredNow(id)
                inFlight.remove(id)
                pending.finish()
            }
        }.start()
    }

    /** Why there is nowhere to send an answer to [id]. */
    private fun noTarget(c: Context, id: String): AnswerWords.Say =
        if (ShownHq.isShown(id)) AnswerWords.Say(c.getString(R.string.fail_send_answer_title), c.getString(R.string.fail_send_answer_unreachable_body))
        else AnswerWords.Say("Not sent", "This phone is no longer signed in to your server HQ.")

    /** The sentence an answer asks to have said in the chat, said in the shown HQ's chat, where the question came from. */
    private suspend fun sayThere(target: Hq, askId: String, line: AskLine.Line): AskLine.Sent {
        if (line.refused != null) return AskLine.Sent.Refused
        val text = line.toSend ?: return AskLine.Sent.Nothing
        val id = AskLine.clientId(askId)
        val frame = ChatConnection.chatFrame(text, null, id, null, emptyList(), null)
        frame.remove("device")
        val sent = FollowedShare.send(HqClient({ target.token }, target.base), frame, id, SAY_MS)
        return if (sent == FollowedShare.Sent.Delivered) AskLine.Sent.Queued else AskLine.Sent.NotSent
    }

    /** Couldn't send your answer, with the reason from the failure catalogue: no reply in time, or a server HQ that cannot be reached. */
    private fun failure(c: Context, e: Exception): AnswerWords.Say {
        val unreachable = e is java.net.ConnectException || e is java.net.UnknownHostException
        return AnswerWords.Say(c.getString(R.string.fail_send_answer_title), c.getString(if (unreachable) R.string.fail_send_answer_unreachable_body else R.string.fail_send_answer_no_reply_body))
    }

    private fun answeredElsewhere(id: String, target: Hq, deadline: Long): Boolean = try {
        val items = JSONObject(get("/api/notifications?state=history&limit=$HISTORY_LIMIT", target, deadline)).optJSONArray("notifications") ?: JSONArray()
        AnswerWords.answeredElsewhere(id, (0 until items.length()).mapNotNull { i -> items.optJSONObject(i)?.let { o -> o.optString("id") to o.optString("state") } })
    } catch (e: Exception) {
        false
    }

    /** The HQ an answer goes to: the one on this phone, over loopback, or the owner's server HQ with its device token. */
    private class Hq(val base: String, val token: String) {
        companion object {
            fun of(c: Context, id: String): Hq? = if (ServerHq.isServer(id)) {
                ServerHq.current(c)?.let { Hq(it.address, it.token) }
            } else if (ShownHq.isShown(id)) {
                ShownHq.link()?.let { Hq(it.base, it.token) }
            } else {
                Hq("http://127.0.0.1:${HubService.PORT}", HubService.token(c))
            }
        }
    }

    /** The phone's own hq gets the token only once it has proved it is hq (ServerProof); until then the answer fails as unreachable. */
    private fun requireProven(target: Hq) {
        if (!ServerProof.ensure(target.base, target.token)) throw java.net.ConnectException("hq has not shown it is the phone's HQ")
    }

    private fun get(path: String, target: Hq, deadline: Long): String {
        requireProven(target)
        val h = Loopback.open(URL(target.base + path))
        try {
            h.connectTimeout = minOf(CONNECT_MS, left(deadline))
            h.readTimeout = left(deadline)
            h.instanceFollowRedirects = false
            h.setRequestProperty("Authorization", "Bearer " + target.token)
            h.setRequestProperty("X-HQ-Client", "android")
            if (h.responseCode !in 200..299) throw java.io.IOException("status ${h.responseCode}")
            return h.inputStream.bufferedReader().use { it.readText() }
        } finally {
            h.disconnect()
        }
    }

    private fun post(path: String, body: JSONObject, target: Hq, deadline: Long, afterWrite: () -> Unit = {}) {
        requireProven(target)
        val h = Loopback.open(URL(target.base + path))
        try {
            h.requestMethod = "POST"
            h.connectTimeout = minOf(CONNECT_MS, left(deadline))
            h.readTimeout = left(deadline)
            h.instanceFollowRedirects = false
            h.doOutput = true
            h.setRequestProperty("Authorization", "Bearer " + target.token)
            h.setRequestProperty("X-HQ-Client", "android")
            h.setRequestProperty("Content-Type", "application/json")
            h.outputStream.use { it.write(body.toString().toByteArray()) }
            afterWrite()
            if (h.responseCode !in 200..299) throw java.io.IOException("status ${h.responseCode}")
        } finally {
            h.disconnect()
        }
    }

    /** A POST whose status and reply are both wanted: an answer to a question may carry a sentence for the chat. */
    private fun postStatusBody(path: String, body: JSONObject, target: Hq, deadline: Long): Pair<Int, String> {
        requireProven(target)
        val h = Loopback.open(URL(target.base + path))
        try {
            h.requestMethod = "POST"
            h.connectTimeout = minOf(CONNECT_MS, left(deadline))
            h.readTimeout = left(deadline)
            h.instanceFollowRedirects = false
            h.doOutput = true
            h.setRequestProperty("Authorization", "Bearer " + target.token)
            h.setRequestProperty("X-HQ-Client", "android")
            h.setRequestProperty("Content-Type", "application/json")
            h.outputStream.use { it.write(body.toString().toByteArray()) }
            val code = h.responseCode
            val reply = if (code in 200..299) h.inputStream.bufferedReader().use { it.readText().take(REPLY_MAX) } else ""
            return code to reply
        } finally {
            h.disconnect()
        }
    }

    /** A POST whose status is the answer: 409 means the dialog was answered elsewhere or moved on, not a failure. */
    private fun postStatus(path: String, body: JSONObject, target: Hq, deadline: Long): Int {
        requireProven(target)
        val h = Loopback.open(URL(target.base + path))
        try {
            h.requestMethod = "POST"
            h.connectTimeout = minOf(CONNECT_MS, left(deadline))
            h.readTimeout = left(deadline)
            h.instanceFollowRedirects = false
            h.doOutput = true
            h.setRequestProperty("Authorization", "Bearer " + target.token)
            h.setRequestProperty("X-HQ-Client", "android")
            h.setRequestProperty("Content-Type", "application/json")
            h.outputStream.use { it.write(body.toString().toByteArray()) }
            return h.responseCode
        } finally {
            h.disconnect()
        }
    }

    /** Milliseconds left of the deadline an answer has, from the tap (a connect can add up to two seconds more); none left means the answer failed. */
    private fun left(deadline: Long): Int = (deadline - SystemClock.elapsedRealtime()).toInt().also { if (it <= 0) throw java.io.IOException("no time left") }

    /**
     * The notification that replaces the asking card: the words, and for a failure Try again (the same tap again) and Open.
     * News of an answer that went through clears itself. [stays] is for words that ask something more of the owner: the question
     * may still be waiting and this card is all the shade has of it, so it stays until dismissed or HQ says it is settled.
     */
    private fun say(c: Context, words: AnswerWords.Say, retry: Intent?, stays: Boolean = false): Notification {
        val icon = android.graphics.drawable.Icon.createWithResource(c, HubService.statIcon(c))
        val b = Notification.Builder(c, AlertPoster.NEEDS).setSmallIcon(HubService.statIcon(c)).setContentTitle(words.title).setAutoCancel(true).setOnlyAlertOnce(true)
            .setContentIntent(AlertPoster.open(c)).setVisibility(Notification.VISIBILITY_PRIVATE).setPublicVersion(AlertPoster.publicVersion(c, AlertPoster.NEEDS))
        words.body?.let { b.setContentText(it).setStyle(Notification.BigTextStyle().bigText(it)) }
        if (words == AnswerWords.sending(Words.of(c))) b.setProgress(0, 0, true).setTimeoutAfter(SENDING_STUCK_MS)
        else if (retry == null) { if (!stays) b.setTimeoutAfter(CLEAR_AFTER_MS) }
        else {
            val again = Notification.Action.Builder(icon, c.getString(R.string.notice_action_try_again), PendingIntent.getBroadcast(c, retry.getStringExtra(ID).hashCode(), Intent(retry), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT))
            // Allowing asks for the phone to be unlocked, so trying it again does too.
            if (retry.getStringExtra(ANSWER) == "approve" && Build.VERSION.SDK_INT >= SDK_AUTH_ACTION) again.setAuthenticationRequired(true)
            b.addAction(again.build())
            b.addAction(Notification.Action.Builder(icon, c.getString(R.string.notice_action_open), AlertPoster.open(c)).build())
        }
        return b.build()
    }

    companion object {
        private const val ID = "id"
        private const val ANSWER = "answer"
        private const val SESSION = "session"
        private const val KIND = "kind"
        private const val TITLE = "title"
        private const val EXCERPT = "excerpt"
        private const val DIALOG = "dialog"
        private const val WRIST = "wrist"
        private const val LOCK = "lock"
        private const val FROM = "from"
        internal const val BATCH = "batch"
        private const val IDS = "ids"
        private const val ASKED = "asked_at"
        private const val ASK_ID = "ask_id"
        private const val ASK_QUESTION = "ask_question"
        private const val ASK_OPTION = "ask_option"
        /** The key of the inline reply on a question's notice: the owner's own words, which are Other. */
        const val KEY_ASK_OTHER = "ask_other_text"
        private const val CHECK_LINES = 81
        private const val HISTORY_LIMIT = 100
        private const val REPLY_MAX = 8_192
        private const val DEADLINE_MS = 10_000L
        /** How long a sentence for the shown HQ's chat may take, inside what a broadcast is allowed. */
        private const val SAY_MS = 6_000L
        /** What a reminder's Snooze button means: an hour. */
        private const val SNOOZE_MINUTES = 60L
        private const val CONNECT_MS = 2_000
        private const val CLEAR_AFTER_MS = 6_000L
        private const val SENDING_STUCK_MS = 15_000L
        private const val SDK_AUTH_ACTION = 31
        private val inFlight: MutableSet<String> = java.util.concurrent.ConcurrentHashMap.newKeySet()

        private fun askBase(c: Context, card: InboxCard, questionId: String): Intent =
            Intent(c, AnswerReceiver::class.java).putExtra(ID, card.id).putExtra(ANSWER, "ask").putExtra(KIND, card.kind.name).putExtra(TITLE, card.title)
                .putExtra(ASKED, card.createdAt).putExtra(ASK_ID, card.ask?.askId).putExtra(ASK_QUESTION, questionId)

        /** A button that answers one question with one option: the id of the ask and the option travel with the tap. */
        fun askIntent(c: Context, card: InboxCard, questionId: String, optionId: String): PendingIntent =
            PendingIntent.getBroadcast(c, (card.id + "ask" + optionId).hashCode(), askBase(c, card, questionId).putExtra(ASK_OPTION, optionId), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)

        /** The inline reply: mutable, so the system can add what the owner typed. */
        fun askOtherIntent(c: Context, card: InboxCard, questionId: String): PendingIntent {
            val mutable = if (Build.VERSION.SDK_INT >= SDK_AUTH_ACTION) PendingIntent.FLAG_MUTABLE else 0
            return PendingIntent.getBroadcast(c, (card.id + "ask-other").hashCode(), askBase(c, card, questionId), mutable or PendingIntent.FLAG_UPDATE_CURRENT)
        }

        /** The "Allow low risk" button of the one "N waiting" notice: the ids of the asks it stands for travel with the tap. */
        fun batchIntent(c: Context, ids: List<String>): PendingIntent {
            val i = Intent(c, AnswerReceiver::class.java).putExtra(ID, BATCH).putExtra(ANSWER, BATCH).putExtra(IDS, ids.toTypedArray())
            return PendingIntent.getBroadcast(c, (BATCH + ids.joinToString(",")).hashCode(), i, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        }

        fun intent(c: Context, card: InboxCard, answer: String, wrist: Boolean = false, lock: Boolean = false, shade: Boolean = false): PendingIntent {
            val i = Intent(c, AnswerReceiver::class.java).putExtra(ID, card.id).putExtra(ANSWER, answer).putExtra(SESSION, card.sessionId)
                .putExtra(KIND, card.kind.name).putExtra(TITLE, card.title).putExtra(EXCERPT, card.excerpt.joinToString("\n")).putExtra(DIALOG, card.dialog != null)
                .putExtra(WRIST, wrist).putExtra(LOCK, lock).putExtra(ASKED, card.createdAt)
            // Only an approval HQ judged names its place (the lock screen always does, as before).
            if (card.reach != null) when {
                wrist -> i.putExtra(FROM, "wrist")
                shade -> i.putExtra(FROM, "shade")
            }
            return PendingIntent.getBroadcast(c, (card.id + answer + wrist + lock + shade).hashCode(), i, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        }
    }
}
