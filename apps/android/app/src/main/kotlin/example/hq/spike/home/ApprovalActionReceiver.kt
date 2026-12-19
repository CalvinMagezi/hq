package example.hq.spike.home

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import example.hq.spike.data.HqServices
import example.hq.spike.data.answerDialog
import example.hq.spike.data.answerNotification
import example.hq.spike.data.notifications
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
        if (verdict != VERDICT_APPROVE && verdict != VERDICT_DENY) return
        val app = context.applicationContext
        val pending = goAsync()
        Thread {
            try {
                answer(app, id, verdict == VERDICT_APPROVE)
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
                        runBlocking { client.answerNotification(id, if (approve) "approve" else "reject") }; true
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

    companion object {
        const val EXTRA_ID = "approval_id"
        const val EXTRA_VERDICT = "verdict"
        const val VERDICT_APPROVE = "approve"
        const val VERDICT_DENY = "deny"
    }
}
