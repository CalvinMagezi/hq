package example.hq.spike.ui.settings

import android.content.Intent
import android.net.Uri
import android.provider.Settings
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.selection.selectable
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
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleResumeEffect
import example.hq.spike.R
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import example.hq.spike.usage.Usage
import example.hq.spike.usage.UsageCore
import example.hq.spike.usage.UsagePrefs
import example.hq.spike.usage.UsageReady
import example.hq.spike.usage.UsageSnapshot
import example.hq.spike.usage.UsageWindow
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** Settings, under the small-switches switch: the apps used most, read on this phone and shown only here. */
@Composable
internal fun UsageSection() {
    val context = LocalContext.current
    var window by remember { mutableStateOf(UsagePrefs.window(context)) }
    var ready by remember { mutableStateOf(Usage.ready(context)) }
    var snapshot by remember { mutableStateOf<UsageSnapshot?>(null) }
    var refresh by remember { mutableStateOf(0) }

    // Read again on every return from Android's settings and whenever the window changes; nothing is kept between looks.
    LifecycleResumeEffect(refresh, window) {
        ready = Usage.ready(context)
        onPauseOrDispose {}
    }
    androidx.compose.runtime.LaunchedEffect(ready, window, refresh) {
        snapshot = if (ready == UsageReady.Ready) withContext(Dispatchers.IO) { Usage.snapshot(context, window) } else null
    }

    Label(stringResource(R.string.usage_section))
    Group {
        Column(Modifier.fillMaxWidth().padding(top = 12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(stringResource(R.string.usage_intro), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(horizontal = 16.dp))
            if (ready == UsageReady.NoAccess) {
                Text(stringResource(R.string.usage_access_missing), style = HqType.BodySm, color = Mts.Amber, modifier = Modifier.padding(horizontal = 16.dp))
                Column(Modifier.padding(horizontal = 16.dp)) {
                    CardButton(stringResource(R.string.usage_access_button), filled = true) {
                        val open = Intent(Settings.ACTION_USAGE_ACCESS_SETTINGS, Uri.parse("package:${context.packageName}")).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                        runCatching { context.startActivity(open) }.onFailure {
                            runCatching { context.startActivity(Intent(Settings.ACTION_USAGE_ACCESS_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
                        }
                    }
                }
            }
            if (ready == UsageReady.Ready) {
                Row(Modifier.padding(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    WindowPill(R.string.usage_window_today, window == UsageWindow.Today) { window = UsageWindow.Today; UsagePrefs.setWindow(context, window) }
                    WindowPill(R.string.usage_window_week, window == UsageWindow.Week) { window = UsageWindow.Week; UsagePrefs.setWindow(context, window) }
                }
                val s = snapshot
                if (s != null) {
                    if (s.lines.isEmpty()) {
                        Text(stringResource(R.string.usage_none), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(horizontal = 16.dp))
                    } else {
                        Text(stringResource(R.string.usage_total, spanWords(s.totalMs)), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(horizontal = 16.dp))
                        s.lines.forEach { l ->
                            Row(Modifier.fillMaxWidth().heightIn(min = 48.dp).padding(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(16.dp), verticalAlignment = Alignment.CenterVertically) {
                                Text(l.label, style = HqType.BodyBold, color = Mts.Ink, modifier = Modifier.weight(1f))
                                Text(spanWords(l.ms), style = HqType.BodySm, color = Mts.InkMuted)
                            }
                        }
                    }
                }
            }
            if (ready == UsageReady.SwitchOff) {
                Text(stringResource(R.string.usage_switch_off), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(horizontal = 16.dp))
            }
        }
    }
}

@Composable
private fun spanWords(ms: Long): String {
    val h = UsageCore.hours(ms)
    val m = UsageCore.minutes(ms)
    return if (h > 0) stringResource(R.string.usage_hours_minutes, h.toString(), m.toString()) else stringResource(R.string.usage_minutes, m.coerceAtLeast(1).toString())
}

@Composable
private fun WindowPill(label: Int, selected: Boolean, onClick: () -> Unit) {
    val shape = androidx.compose.foundation.shape.CircleShape
    androidx.compose.foundation.layout.Box(
        Modifier.heightIn(min = 48.dp).selectable(selected = selected, role = Role.RadioButton, onClick = onClick)
            .then(if (selected) Modifier.background(Mts.BrandGreen, shape) else Modifier.border(1.dp, Mts.Line, shape))
            .padding(horizontal = 20.dp, vertical = 8.dp),
        contentAlignment = Alignment.Center,
    ) { Text(stringResource(label), style = HqType.BodySmBold, color = if (selected) Mts.OnGreen else Mts.Ink) }
}
