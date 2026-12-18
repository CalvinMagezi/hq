package example.hq.spike.update

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller

/**
 * Receives Android's answer to an install session. When it needs the owner's confirmation the updater is told, so the screen says so
 * (a row, a line, a button) however it goes: the confirm opens at once while the app is in front, and a notice carries it otherwise.
 * An answer about a session the updater already put away is ignored.
 */
class InstallResultReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)
        val session = intent.getIntExtra(PackageInstaller.EXTRA_SESSION_ID, -1)
        if (status == PackageInstaller.STATUS_PENDING_USER_ACTION) {
            if (!Updater.sessionIsCurrent(context, session)) return
            val confirm = if (android.os.Build.VERSION.SDK_INT >= 33) intent.getParcelableExtra(Intent.EXTRA_INTENT, Intent::class.java) else @Suppress("DEPRECATION") intent.getParcelableExtra(Intent.EXTRA_INTENT)
            Updater.confirmPending(context, confirm)
            return
        }
        Updater.finished(context, status, intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE), session)
    }
}
