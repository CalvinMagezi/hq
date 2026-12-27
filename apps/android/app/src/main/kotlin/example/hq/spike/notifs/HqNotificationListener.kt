package example.hq.spike.notifs

import android.app.KeyguardManager
import android.app.Notification
import android.app.RemoteInput
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.content.IntentFilter
import android.os.Build
import android.os.Bundle
import android.service.notification.NotificationListenerService
import android.service.notification.StatusBarNotification
import androidx.core.content.ContextCompat
import example.hq.spike.control.AuditLine
import example.hq.spike.control.ControlCore
import example.hq.spike.control.PhoneControl
import example.hq.spike.control.Rung
import example.hq.spike.voice.ScreenContextRules

/**
 * Reads the notifications on this phone so the HQ home screen can show dots and a panel, and so the owner can reply in place.
 * Everything stays on the phone: no model, no HQ, no log, no file (docs/security/PHONE_CONTROL.md, test NotifsBoundaryTest).
 * It holds anything only while the owner's Small switches rung is on, never for an app on the deny list or one the owner muted,
 * and it drops every word the moment the screen locks. A watch the owner turned on reads its own app's notifications as they
 * arrive ([NotifTap]) and keeps nothing.
 */
class HqNotificationListener : NotificationListenerService() {
    private val replied = ReplyMemory()
    private var receiver: BroadcastReceiver? = null

    override fun onListenerConnected() {
        instance = this
        PhoneControl.attach(this)
        NotifStore.watch { NotifProvider.changed(applicationContext) }
        val r = object : BroadcastReceiver() {
            override fun onReceive(context: Context, intent: Intent) {
                if (intent.action == Intent.ACTION_SCREEN_OFF) NotifStore.blank() else rebuild()
            }
        }
        val filter = IntentFilter().apply { addAction(Intent.ACTION_SCREEN_OFF); addAction(Intent.ACTION_USER_PRESENT) }
        // Exported so the unlock is heard: it comes from the system's lock screen app. Only Android may send either.
        ContextCompat.registerReceiver(this, r, filter, ContextCompat.RECEIVER_EXPORTED)
        receiver = r
        rebuild()
    }

    override fun onListenerDisconnected() = release()

    override fun onDestroy() {
        release()
        super.onDestroy()
    }

    private fun release() {
        receiver?.let { runCatching { unregisterReceiver(it) } }
        receiver = null
        if (instance === this) instance = null
        NotifStore.clear()
        NotifStore.watch {}
    }

    override fun onNotificationPosted(sbn: StatusBarNotification) {
        tap(sbn)
        if (!on()) { NotifStore.clear(); return }
        hold(sbn)?.let { NotifStore.put(it, System.currentTimeMillis()) }
    }

    override fun onNotificationRemoved(sbn: StatusBarNotification) = NotifStore.remove(sbn.key)

    /** Refills the store from the shade. Called when the listener connects, when the phone unlocks, and when the provider is asked while empty. */
    fun rebuild() {
        if (!on()) { NotifStore.clear(); return }
        val all = runCatching { activeNotifications }.getOrNull().orEmpty()
        NotifStore.replace(all.mapNotNull { hold(it) }, System.currentTimeMillis())
    }

    private fun on(): Boolean {
        PhoneControl.attach(this)
        return ControlCore.allows(PhoneControl.state(), Rung.Switches, System.currentTimeMillis())
    }

    private fun locked(): Boolean = getSystemService(KeyguardManager::class.java)?.isDeviceLocked ?: true

    /** What the deny and mute rules look at: the package and the flags, never a word of the notification. */
    private fun facts(sbn: StatusBarNotification): NotifFacts {
        val n = sbn.notification
        return NotifFacts(
            pkg = sbn.packageName,
            ongoing = n.flags and (Notification.FLAG_ONGOING_EVENT or Notification.FLAG_FOREGROUND_SERVICE) != 0,
            groupSummary = n.flags and Notification.FLAG_GROUP_SUMMARY != 0,
            secret = n.visibility == Notification.VISIBILITY_SECRET,
        )
    }

    private fun accepted(facts: NotifFacts): Boolean = NotifCore.accept(facts, { ScreenContextRules.denied(it, packageName) }, NotifMutes.all(this))

    /**
     * A watch the owner turned on is its own consent, so it does not wait for the Small switches rung. It reads words only for an app
     * it names, and never for one on the deny list or muted.
     */
    private fun tap(sbn: StatusBarNotification) {
        val reader = NotifTap.reader ?: return
        if (!accepted(facts(sbn))) return
        val x = sbn.notification.extras
        val label = appLabel(x)
        if (!reader.wants(sbn.packageName, label)) return
        val title = x.getCharSequence(Notification.EXTRA_TITLE)?.toString()
        val text = x.getCharSequence(Notification.EXTRA_TEXT) ?: x.getCharSequence(Notification.EXTRA_BIG_TEXT)
        reader.posted(sbn.key, sbn.packageName, label, title, text?.toString())
    }

    private fun appLabel(x: Bundle): String? {
        @Suppress("DEPRECATION")
        val info = x.getParcelable<ApplicationInfo>(EXTRA_APP_INFO) ?: return null
        return runCatching { packageManager.getApplicationLabel(info).toString() }.getOrNull()
    }

    /** The row to hold, or null. The deny and mute rules run on the package name alone, before any word of the notification is read. */
    private fun hold(sbn: StatusBarNotification): NotifItem? {
        val n = sbn.notification
        val facts = facts(sbn)
        if (!accepted(facts)) return null
        val x = n.extras
        val convo = x.getCharSequence(Notification.EXTRA_CONVERSATION_TITLE)?.toString() ?: n.shortcutId ?: n.group
        val text = x.getCharSequence(Notification.EXTRA_TEXT) ?: x.getCharSequence(Notification.EXTRA_BIG_TEXT)
        return NotifCore.item(sbn.key, facts, convo, x.getCharSequence(Notification.EXTRA_TITLE), text, sbn.postTime, replyAction(n) != null, locked())
    }

    private fun replyAction(n: Notification): Notification.Action? =
        n.actions?.firstOrNull { a -> a.remoteInputs?.any { it.allowFreeFormInput } == true }

    /**
     * Sends [text] through the notification's own reply box. It is an action like any other: it goes through [PhoneControl] (the
     * rung, the HQ is acting notice with Stop, the audit of ids and codes) and a repeated [requestId] never sends twice.
     */
    fun reply(key: String, text: String, requestId: String): ReplyOutcome {
        if (text.isBlank()) return ReplyOutcome.Empty
        if (!replied.first(requestId)) return ReplyOutcome.Repeat
        val token = PhoneControl.begin(Rung.Switches, ACTION_REPLY) ?: return ReplyOutcome.NotAllowed
        var outcome = ReplyOutcome.Failed
        try {
            val sbn = runCatching { getActiveNotifications(arrayOf(key)) }.getOrNull()?.firstOrNull()
            // Checked again here: the deny list and the mute list apply to a reply as much as to a read.
            val allowed = sbn != null && !ScreenContextRules.denied(sbn.packageName, packageName) && sbn.packageName !in NotifMutes.all(this)
            val action = if (allowed) replyAction(sbn!!.notification) else null
            if (action == null) { outcome = ReplyOutcome.NoReplyBox; return outcome }
            val inputs = action.remoteInputs
            val input = inputs.first { it.allowFreeFormInput }
            val intent = Intent()
            RemoteInput.addResultsToIntent(inputs, intent, Bundle().apply { putCharSequence(input.resultKey, text.take(MAX_REPLY)) })
            if (Build.VERSION.SDK_INT >= 28) RemoteInput.setResultsSource(intent, RemoteInput.SOURCE_FREE_FORM_INPUT)
            action.actionIntent.send(this, 0, intent)
            outcome = ReplyOutcome.Sent
        } catch (e: Exception) {
            outcome = ReplyOutcome.Failed
        } finally {
            PhoneControl.end(token, ACTION_REPLY, Rung.Switches, if (outcome == ReplyOutcome.Sent) AuditLine.Outcome.Ok else AuditLine.Outcome.Failed)
        }
        return outcome
    }

    companion object {
        /** The machine name this action has in the HQ is acting notice and the audit. */
        const val ACTION_REPLY = "notif.reply"
        private const val MAX_REPLY = 2000
        /** The app a notification came from, which Android puts in its extras. */
        private const val EXTRA_APP_INFO = "android.appInfo"

        @Volatile var instance: HqNotificationListener? = null
            private set
    }
}
