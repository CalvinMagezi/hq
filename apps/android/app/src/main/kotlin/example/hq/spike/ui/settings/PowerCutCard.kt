package example.hq.spike.ui.settings

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import example.hq.spike.R
import example.hq.spike.hotspot.PowerCutHotspot
import example.hq.spike.ui.helpers.OutlineButton
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

/**
 * Settings, Permissions and privacy: the hotspot that comes on when home Wi-Fi goes (docs/POWER_CUTS.md), for the phone
 * that stays at home. Off until the owner turns it on here, on the Wi-Fi to treat as home. Not offered from Android 16,
 * where only the system may start a hotspot.
 */
@Composable
internal fun PowerCutCard() {
    if (!PowerCutHotspot.supported()) return
    val context = LocalContext.current
    var on by remember { mutableStateOf(PowerCutHotspot.enabled(context)) }
    var allowed by remember { mutableStateOf(PowerCutHotspot.allowed(context)) }
    var said by remember { mutableStateOf<Int?>(null) }
    var trying by remember { mutableStateOf(false) }
    val owner = LocalLifecycleOwner.current
    DisposableEffect(owner) {
        val observer = LifecycleEventObserver { _, e -> if (e == Lifecycle.Event.ON_RESUME) allowed = PowerCutHotspot.allowed(context) }
        owner.lifecycle.addObserver(observer)
        onDispose { owner.lifecycle.removeObserver(observer) }
    }

    Label(stringResource(R.string.powercut_section))
    Group {
        Column(Modifier.fillMaxWidth().padding(bottom = 8.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Row(
                Modifier.fillMaxWidth().heightIn(min = 64.dp).padding(horizontal = 16.dp, vertical = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(16.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(Modifier.weight(1f)) {
                    Text(stringResource(R.string.powercut_title), style = HqType.BodyBold, color = Mts.Ink)
                    Text(stringResource(R.string.powercut_detail), style = HqType.BodySm, color = Mts.InkMuted)
                }
                Switch(
                    checked = on,
                    onCheckedChange = { next ->
                        said = null
                        // Turning it on needs a home to come back to: the Wi-Fi the phone is on now, unless one is saved.
                        if (next && !PowerCutHotspot.useCurrentWifiAsHome(context) && !PowerCutHotspot.hasHome(context)) {
                            said = R.string.powercut_join_wifi
                        } else {
                            PowerCutHotspot.setEnabled(context, next)
                            on = next
                            if (next) said = R.string.powercut_home_saved
                        }
                    },
                    colors = SwitchDefaults.colors(
                        checkedTrackColor = Mts.BrandGreen,
                        checkedThumbColor = Mts.OnGreen,
                        checkedBorderColor = Mts.BrandGreen,
                        uncheckedTrackColor = Mts.Surface200,
                        uncheckedThumbColor = Mts.Line,
                        uncheckedBorderColor = Mts.Line,
                    ),
                )
            }
            val inset = Modifier.padding(horizontal = 16.dp)
            said?.let { Text(stringResource(it), style = HqType.BodySm, color = Mts.Ink, modifier = inset) }
            if (on && !allowed) {
                Text(stringResource(R.string.powercut_needs_android), style = HqType.BodySm, color = Mts.Amber, modifier = inset)
                Column(inset) { OutlineButton(stringResource(R.string.powercut_allow)) { context.startActivity(PowerCutHotspot.allowIntent(context)) } }
            }
            if (on && allowed) {
                Column(inset, verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlineButton(stringResource(if (trying) R.string.powercut_trying else R.string.powercut_try), enabled = !trying) {
                        trying = true
                        said = null
                        PowerCutHotspot.tryNow(context) { trial ->
                            said = trialWords(trial)
                            trying = false
                        }
                    }
                    OutlineButton(stringResource(R.string.powercut_use_this)) {
                        said = if (PowerCutHotspot.useCurrentWifiAsHome(context)) R.string.powercut_use_done else R.string.powercut_join_wifi
                    }
                }
            }
        }
    }
}

private fun trialWords(t: PowerCutHotspot.Trial): Int = when (t) {
    PowerCutHotspot.Trial.Worked -> R.string.powercut_try_ok
    PowerCutHotspot.Trial.Refused -> R.string.powercut_try_refused
    PowerCutHotspot.Trial.LeftOn -> R.string.powercut_try_left_on
    PowerCutHotspot.Trial.AlreadyOn -> R.string.powercut_try_already_on
}
