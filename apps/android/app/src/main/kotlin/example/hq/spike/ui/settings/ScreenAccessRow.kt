package example.hq.spike.ui.settings

import android.content.ComponentName
import android.content.Context
import android.content.Intent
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
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import example.hq.spike.R
import example.hq.spike.screen.HqScreenService
import example.hq.spike.ui.helpers.OutlineButton
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

/** Whether Android has been told to let HQ's screen service run, which only the owner can do, in Android's own settings. */
internal object ScreenAccess {
    fun granted(c: Context): Boolean {
        val own = ComponentName(c, HqScreenService::class.java)
        val on = Settings.Secure.getString(c.contentResolver, Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES).orEmpty()
        return on.split(':').any { ComponentName.unflattenFromString(it) == own }
    }

    fun open(c: Context) {
        c.startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    }
}

/** Under the Screen control switch while it is on and Android has not allowed it yet: what to do, and the way there. */
@Composable
internal fun ScreenAccessRow() {
    val c = LocalContext.current
    var granted by remember { mutableStateOf(ScreenAccess.granted(c)) }
    val owner = LocalLifecycleOwner.current
    DisposableEffect(owner) {
        val obs = LifecycleEventObserver { _, e -> if (e == Lifecycle.Event.ON_RESUME) { granted = ScreenAccess.granted(c) } }
        owner.lifecycle.addObserver(obs)
        onDispose { owner.lifecycle.removeObserver(obs) }
    }
    if (granted) return
    // Android 13 and newer holds this back for an app that no store installed, until the owner allows it in the app's settings.
    val hint = Build.VERSION.SDK_INT >= 33 && !NotifListenerFacts.installedFromStore(c)
    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(stringResource(R.string.control_screen_needs_android), style = HqType.BodySm, color = Mts.Amber)
        if (hint) Text(stringResource(R.string.control_screen_restricted), style = HqType.BodySm, color = Mts.InkMuted)
        OutlineButton(stringResource(R.string.control_screen_open_settings)) { ScreenAccess.open(c) }
        if (hint) OutlineButton(stringResource(R.string.control_screen_app_info)) { NotifListenerFacts.openAppInfo(c) }
    }
}
