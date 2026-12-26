package example.hq.spike.ui.settings

import android.os.Build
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
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.control.ControlState
import example.hq.spike.control.ControlStore
import example.hq.spike.control.PhoneControl
import example.hq.spike.control.Rung
import example.hq.spike.control.Who
import example.hq.spike.home.HqStateFeed
import example.hq.spike.notifs.NotifStore
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts

/** What each switch is called and says, by rung. Operator mode has no switch until something is built on it. */
internal object ControlWords {
    fun title(r: Rung): Int? = when (r) {
        Rung.Switches -> R.string.control_rung1_title
        Rung.Home -> R.string.control_rung2_title
        Rung.Shell -> R.string.control_rung3_title
        Rung.Operator -> R.string.control_rung4_title
    }

    fun detail(r: Rung): Int? = when (r) {
        Rung.Switches -> R.string.control_rung1_detail
        Rung.Home -> R.string.control_rung2_detail
        Rung.Shell -> R.string.control_rung3_detail
        Rung.Operator -> R.string.control_rung4_detail
    }

    /** The rungs that get a switch on this phone: the home screen one only once the HQ launcher is installed. */
    fun shown(launcherInstalled: Boolean, sdk: Int = Build.VERSION.SDK_INT): List<Rung> = Rung.entries.filter {
        title(it) != null && (it != Rung.Home || launcherInstalled) && (it != Rung.Operator || sdk >= 30)
    }

    /** Whole minutes left, rounded up, for a rung that turns itself off; null when it does not. */
    fun minutesLeft(s: ControlState, r: Rung, now: Long): Int? = s.on[r]?.expiresAtMs?.let { ((it - now + 59_999) / 60_000).toInt().coerceAtLeast(1) }
}

/** Settings, Permissions and privacy: one switch per rung of what HQ may do on this phone, each off until the owner turns it on. */
@Composable
internal fun ControlCard() {
    val context = LocalContext.current
    PhoneControl.attach(context)
    var state by remember { mutableStateOf(PhoneControl.state()) }
    val launcher = remember { HqStateFeed.launcherInstalled(context) }
    val now = System.currentTimeMillis()

    Label(stringResource(R.string.control_section))
    Group {
        Column(Modifier.fillMaxWidth().padding(top = 12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(stringResource(R.string.control_intro), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(horizontal = 16.dp))
            ControlWords.shown(launcher).forEach { rung ->
                val on = rung in state.on
                val left = ControlWords.minutesLeft(state, rung, now)
                Row(
                    Modifier.fillMaxWidth().heightIn(min = 64.dp).padding(horizontal = 16.dp, vertical = 8.dp),
                    horizontalArrangement = Arrangement.spacedBy(16.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(Modifier.weight(1f)) {
                        Text(stringResource(ControlWords.title(rung)!!), style = HqType.BodyBold, color = Mts.Ink)
                        Text(stringResource(ControlWords.detail(rung)!!), style = HqType.BodySm, color = Mts.InkMuted)
                        if (left != null) Text(stringResource(R.string.control_rung_minutes_left, left.toString()), style = HqType.BodySm, color = Mts.Amber)
                    }
                    Switch(
                        checked = on,
                        onCheckedChange = { next ->
                            if (next) PhoneControl.enable(rung, Who.Owner) else PhoneControl.disable(rung)
                            // Turning Small switches off also drops every notification held for the HQ home screen.
                            if (!next && rung == Rung.Switches) NotifStore.clear()
                            state = PhoneControl.state()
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
                if (rung == Rung.Operator && on) ScreenAccessRow()
            }
            NotifListenerRow(rungOn = Rung.Switches in state.on)
        }
    }
    // What the small-switches switch unlocks. Each part reads the phone itself and shows nothing unless the switch is on.
    if (Rung.Switches in state.on) {
        ModesSection()
        UsageSection()
    }
}
