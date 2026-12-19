package example.hq.spike.ui.settings

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalLifecycleOwner
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import example.hq.spike.R
import example.hq.spike.control.Rung
import example.hq.spike.notifs.NotifSetup
import example.hq.spike.notifs.NotifSetupStep
import example.hq.spike.notifs.NotifStore
import example.hq.spike.ui.helpers.OutlineButton
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

/** What Android says about this app's notification access, and whether a store installed the app. Plain facts, no notification words. */
internal object NotifListenerFacts {
    /** Whether the owner has allowed notification access for this app in Android. */
    fun granted(c: Context): Boolean =
        Settings.Secure.getString(c.contentResolver, "enabled_notification_listeners").orEmpty().split(':').any { it.startsWith(c.packageName + "/") }

    fun installedFromStore(c: Context): Boolean = try {
        if (Build.VERSION.SDK_INT >= 30) c.packageManager.getInstallSourceInfo(c.packageName).installingPackageName != null
        else @Suppress("DEPRECATION") c.packageManager.getInstallerPackageName(c.packageName) != null
    } catch (e: Exception) { false }

    fun openAccess(c: Context) {
        val i = Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        runCatching { c.startActivity(i) }
    }

    fun openAppInfo(c: Context) {
        val i = Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:${c.packageName}")).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        runCatching { c.startActivity(i) }
    }
}

/**
 * Under the Small switches row: the way to let the phone read its own notifications for the HQ home screen, and the button that
 * clears what is held. The words of a notification are never drawn here.
 */
@Composable
internal fun NotifListenerRow(rungOn: Boolean) {
    val c = LocalContext.current
    var granted by remember { mutableStateOf(NotifListenerFacts.granted(c)) }
    var cleared by remember { mutableStateOf(false) }
    val owner = LocalLifecycleOwner.current
    DisposableEffect(owner) {
        val obs = LifecycleEventObserver { _, e -> if (e == Lifecycle.Event.ON_RESUME) { granted = NotifListenerFacts.granted(c) } }
        owner.lifecycle.addObserver(obs)
        onDispose { owner.lifecycle.removeObserver(obs) }
    }
    val step = NotifSetup.next(rungOn, granted)
    val hint = step == NotifSetupStep.OpenAccess && NotifSetup.needsRestrictedHint(Build.VERSION.SDK_INT, NotifListenerFacts.installedFromStore(c))
    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(stringResource(R.string.notifs_title), style = HqType.BodyBold, color = Mts.Ink)
        Text(stringResource(R.string.notifs_detail), style = HqType.BodySm, color = Mts.InkMuted)
        when (step) {
            NotifSetupStep.TurnOnSwitch -> Text(stringResource(R.string.notifs_needs_switch), style = HqType.BodySm, color = Mts.InkMuted)
            NotifSetupStep.OpenAccess -> {
                Text(stringResource(R.string.notifs_needs_access), style = HqType.BodySm, color = Mts.InkMuted)
                if (hint) Text(stringResource(R.string.notifs_restricted_hint), style = HqType.BodySm, color = Mts.InkMuted)
                OutlineButton(stringResource(R.string.notifs_open_access)) { NotifListenerFacts.openAccess(c) }
                if (hint) OutlineButton(stringResource(R.string.notifs_open_app_info)) { NotifListenerFacts.openAppInfo(c) }
            }
            NotifSetupStep.Done -> {
                Text(stringResource(R.string.notifs_access_on), style = HqType.BodySm, color = Mts.InkMuted)
                OutlineButton(stringResource(R.string.notifs_clear)) { NotifStore.clear(); cleared = true }
                if (cleared) Text(stringResource(R.string.notifs_cleared), style = HqType.BodySm, color = Mts.InkMuted)
            }
        }
    }
}
