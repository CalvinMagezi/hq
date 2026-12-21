package example.hq.spike.home

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import example.hq.spike.AlertPoster
import example.hq.spike.HubService
import example.hq.spike.R
import example.hq.spike.data.AskLine
import example.hq.spike.data.HqServices
import example.hq.spike.data.ReachFacts
import example.hq.spike.data.answerAsk
import example.hq.spike.data.answerDialog
import example.hq.spike.data.answerNotification
import example.hq.spike.data.notifications
import example.hq.spike.ui.helpers.AnswerWords
import example.hq.spike.ui.inbox.AskDrafts
import kotlinx.coroutines.runBlocking

/**
 * Takes the launcher's Approve or Deny tap for one pending permission request. The launcher has no network, so it sends
 * only the request id and the verdict over an explicit broadcast protected by the separate APPROVE_REQUEST signature
 * permission (never READ_STATE, which is read-only). This receiver answers through the app's HQ client, then refreshes
 * the state the launcher reads; a failed answer is recorded as a short error row rather than shown as a success.
 */
class ApprovalActionReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val id = intent.getStringExtra(EXTRA_ID)?.trim()?.takeIf { it.isNotEmpty() } ?: return
        val verdict = intent.getStringExtra(EXTRA_VERDICT)
        val option = intent.getStringExtra(EXTRA_ASK_OPTION)?.trim()?.takeIf { it.isNotEmpty() }
        if (option == null && verdict != VERDICT_APPROVE && verdict != VERDICT_DENY) return
        val app = context.applicationContext
        val pending = goAsync()
        Thread {
            try {
                if (option != null) answerAskOption(app, id, option) else answer(app, id, verdict == VERDICT_APPROVE)
            } catch (e: Exception) {
                HqStateFeed.applyFailure(app)
            } finally {
                pending.finish()
            }
        }.start()
    }

    private fun answer(c: Context, id: String, approve: Boolean) {
        val client = HqServices.get(c).background
        val before = runCatching { runBlocking { client.notifications("pending", 50) } }.getOrNull()
        var ok = before != null
        val item = before?.items?.firstOrNull { it.id == id }
        if (item != null) {
            ok = try {
                when (approvalRoute(item)) {
                    ApprovalRoute.Dialog -> {
                        runBlocking { client.answerDialog(id, if (approve) "approve" else "decline") }; true
                    }
                    ApprovalRoute.Sandbox -> {
                        runBlocking { client.answerNotification(id, if (approve) "approve" else "dismiss") }; true
                    }
                    ApprovalRoute.Approval -> {
                        // HQ's word for this card decides what the launcher may do; HQ checks the answer again and names where it came from.
                        val reach = item.reach
                        if (approve && reach != null && reach.at(ReachFacts.HOME) != ReachFacts.ALLOW) {
                            false
                        } else {
                            runBlocking { client.answerNotification(id, if (approve) "approve" else "reject", from = if (reach != null) "home" else null) }; true
                        }
                    }
                    null -> false
                }
            } catch (e: Exception) {
                false
            }
        }
        val fresh = runCatching { runBlocking { client.notifications("pending", 50) } }.getOrNull()
        if (fresh != null) {
            HqStateFeed.applyInbox(c, fresh.items, failed = !ok)
        } else if (ok && before != null) {
            HqStateFeed.applyInbox(c, before.items.filterNot { it.id == id }, failed = false)
        } else {
            HqStateFeed.applyFailure(c)
        }
        HqStateFeed.refreshNow(c)
    }

    /**
     * One tap on an ask's button. Only the option the server marked quick for that ask is taken, so a stale or forged id cannot
     * answer a question with a choice HQ never offered for one tap.
     */
    private fun answerAskOption(c: Context, id: String, optionId: String) {
        val client = HqServices.get(c).background
        val before = runCatching { runBlocking { client.notifications("pending", 50) } }.getOrNull()
        val ask = before?.items?.firstOrNull { it.id == id }?.ask?.takeIf { it.open }
        val quick = ask?.quick?.takeIf { q -> q.options.any { it.id == optionId } && (ask.risk == "R0" || ask.risk == "R1") }
        var ok = false
        if (ask != null && quick != null) {
            val line = try {
                runBlocking { client.answerAsk(ask.askId, AskDrafts.quickAnswers(quick.questionId, optionId)) }
            } catch (e: Exception) {
                null
            }
            ok = line != null
            if (line != null) {
                // The answer is in. A sentence it carries goes to the chat now, once, with no card open to send it; the words of a refusal
                // have no row on the launcher, so they come as a notice.
                val sent = try { runBlocking { AskLine.deliver(c, ask.askId, line) } } catch (e: Exception) { AskLine.Sent.NotSent }
                if (sent == AskLine.Sent.Refused || sent == AskLine.Sent.NotSent) tellAskOutcome(c, id, sent, line.refused)
            }
        }
        val fresh = runCatching { runBlocking { client.notifications("pending", 50) } }.getOrNull()
        if (fresh != null) {
            HqStateFeed.applyInbox(c, fresh.items, failed = !ok && ask != null)
        } else if (ok && before != null) {
            HqStateFeed.applyInbox(c, before.items.filterNot { it.id == id }, failed = false)
        } else {
            HqStateFeed.applyFailure(c)
        }
        HqStateFeed.refreshNow(c)
    }

    /** Says on a notice what the launcher has no row for: the server's reason it would not do what was chosen, or that the sentence for the chat went nowhere. */
    private fun tellAskOutcome(c: Context, id: String, sent: AskLine.Sent, refused: String?) {
        val say = AnswerWords.askSaid(
            sent, refused, c.getString(R.string.ask_notice_sent_title), c.getString(R.string.ask_notice_sent_body), c.getString(R.string.ask_notice_line_not_sent_body),
        )
        val note = android.app.Notification.Builder(c, AlertPoster.NEEDS).setSmallIcon(HubService.statIcon(c)).setContentTitle(say.title).setContentText(say.body)
            .setAutoCancel(true).setContentIntent(AlertPoster.open(c)).setVisibility(android.app.Notification.VISIBILITY_PRIVATE)
            .setPublicVersion(AlertPoster.publicVersion(c, AlertPoster.NEEDS)).build()
        c.getSystemService(android.app.NotificationManager::class.java).notify(AlertPoster.notificationId(id), note)
    }

    companion object {
        const val EXTRA_ASK_OPTION = "ask_option"
        const val EXTRA_ID = "approval_id"
        const val EXTRA_VERDICT = "verdict"
        const val VERDICT_APPROVE = "approve"
        const val VERDICT_DENY = "deny"
    }
}
