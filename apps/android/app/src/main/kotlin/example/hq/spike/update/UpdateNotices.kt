package example.hq.spike.update

import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import example.hq.spike.AlertPoster
import example.hq.spike.HubService
import example.hq.spike.R
import example.hq.spike.ShellActivity
import example.hq.spike.download.DownloadWords
import example.hq.spike.ui.shell.Words

/** The update notices on the App updates channel: silent, one found notice per version, then a reminder, and each tap opens the update page. */
object UpdateNotices {
    enum class Kind { Found, Reminder }

    const val LINK = "hq://settings/update"
    private const val DAY_MS = 24L * 60 * 60 * 1000
    private const val REMIND_MS = 7 * DAY_MS
    private const val ID = 7_950
    private const val BACK_SHOWN_MS = 10L * 60 * 1000

    /**
     * Whether to post now: the first time a version is seen, then once a week, and an urgent one once a day. [firstAt] and
     * [lastAt] are 0 until posted for this version. [anyLastAt] is when a notice about any version was last posted: new
     * versions arrive several times a day, and unless one is urgent they are told at most once a day.
     */
    fun due(firstAt: Long, lastAt: Long, now: Long, urgent: Boolean, anyLastAt: Long = 0): Kind? = when {
        firstAt <= 0 && !urgent && anyLastAt > 0 && now - anyLastAt in 0 until DAY_MS -> null
        firstAt <= 0 -> Kind.Found
        now < lastAt -> null
        now - lastAt >= (if (urgent) DAY_MS else REMIND_MS) -> Kind.Reminder
        else -> null
    }

    fun found(c: Context, m: ChannelManifest, kind: Kind) {
        val w = Words.of(c)
        val body = if (kind == Kind.Found) {
            w.s(R.string.upd_n_found_body, m.version, DownloadWords.size(w, Updater.downloadSize(m)))
        } else {
            w.s(R.string.upd_n_remind_body, m.version)
        }
        post(c, w.s(R.string.upd_n_found_title), body)
    }

    fun downloaded(c: Context, m: ChannelManifest) {
        val w = Words.of(c)
        post(c, w.s(R.string.upd_n_downloaded_title, m.version), w.s(R.string.upd_n_downloaded_body), w.s(R.string.upd_n_install))
    }

    /** Android's installer is waiting for the owner's OK and the app is away: one tap opens the Update page, where "Confirm install" is the one button. */
    fun confirmNeeded(c: Context, version: String) {
        val w = Words.of(c)
        post(c, w.s(R.string.upd_n_confirm_title, version), w.s(R.string.upd_n_confirm_body), w.s(R.string.upd_n_confirm))
    }

    /**
     * The update went through. A quiet notice when the app was away; when it was open Android closed it under the owner's thumb,
     * so the notice pops up on its own channel and one tap opens the app again.
     */
    fun installed(c: Context, version: String, comeBack: Boolean = false) {
        val w = Words.of(c)
        if (!comeBack) { post(c, w.s(R.string.upd_n_installed_title, version), w.s(R.string.upd_n_installed_body)); return }
        val back = PendingIntent.getActivity(
            c, ID, Intent(c, ShellActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val b = Notification.Builder(c, AlertPoster.APP_BACK).setSmallIcon(HubService.statIcon(c)).setContentTitle(w.s(R.string.upd_n_installed_title, version)).setContentText(w.s(R.string.upd_n_back_body))
            .setContentIntent(back).setAutoCancel(true).setTimeoutAfter(BACK_SHOWN_MS)
        c.getSystemService(NotificationManager::class.java)?.notify(ID, b.build())
    }

    /** The engine's first install waits for one OK. */
    fun engineOffered(c: Context) {
        val w = Words.of(c)
        post(c, w.s(R.string.engine_n_title), w.s(R.string.engine_n_body))
    }

    /** The engine kept stopping, so the app went back to its own hq. */
    fun engineSetAside(c: Context) {
        val w = Words.of(c)
        post(c, w.s(R.string.engine_n_back_title), w.s(R.string.engine_n_back_body))
    }

    fun withdrawn(c: Context, version: String) {
        val w = Words.of(c)
        post(c, w.s(R.string.update_withdrawn_title, version), w.s(R.string.upd_n_withdrawn_body))
    }

    fun clear(c: Context) = c.getSystemService(NotificationManager::class.java)?.cancel(ID)

    private fun post(c: Context, title: String, body: String, action: String? = null) {
        val tap = AlertPoster.open(c, LINK)
        val b = Notification.Builder(c, AlertPoster.APP_UPDATES).setSmallIcon(HubService.statIcon(c)).setContentTitle(title).setContentText(body)
            .setContentIntent(tap).setAutoCancel(true).setOnlyAlertOnce(true)
        if (action != null) b.addAction(Notification.Action.Builder(null, action, tap).build())
        c.getSystemService(NotificationManager::class.java)?.notify(ID, b.build())
    }
}
