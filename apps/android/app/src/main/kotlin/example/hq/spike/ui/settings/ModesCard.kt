package example.hq.spike.ui.settings

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.provider.Settings
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.Icon
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleResumeEffect
import example.hq.spike.R
import example.hq.spike.modes.Mode
import example.hq.spike.modes.ModeRunner
import example.hq.spike.modes.SetResult
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** The words for each mode. */
internal object ModeWords {
    fun name(m: Mode): Int = when (m) {
        Mode.Normal -> R.string.mode_normal
        Mode.Meeting -> R.string.mode_meeting
        Mode.Focus -> R.string.mode_focus
        Mode.Night -> R.string.mode_night
        Mode.Driving -> R.string.mode_driving
    }

    fun detail(m: Mode): Int = when (m) {
        Mode.Normal -> R.string.mode_normal_detail
        Mode.Meeting -> R.string.mode_meeting_detail
        Mode.Focus -> R.string.mode_focus_detail
        Mode.Night -> R.string.mode_night_detail
        Mode.Driving -> R.string.mode_driving_detail
    }

    /** `22:00` from minutes since midnight. */
    fun clock(minutes: Int): String = "%02d:%02d".format(minutes / 60, minutes % 60)

    /** One hour earlier or later, around the clock. */
    fun step(minutes: Int, hours: Int): Int = ((minutes + hours * 60) % 1440 + 1440) % 1440
}

/** A row with a title, a line under it and a switch, pressed anywhere. */
@Composable
internal fun SwitchLine(title: String, detail: String, on: Boolean, onToggle: (Boolean) -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 64.dp).toggleable(value = on, role = Role.Switch, onValueChange = onToggle).padding(horizontal = 16.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(16.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(title, style = HqType.BodyBold, color = Mts.Ink)
            Text(detail, style = HqType.BodySm, color = Mts.InkMuted)
        }
        Switch(
            checked = on, onCheckedChange = null,
            colors = SwitchDefaults.colors(
                checkedTrackColor = Mts.BrandGreen, checkedThumbColor = Mts.OnGreen, checkedBorderColor = Mts.BrandGreen,
                uncheckedTrackColor = Mts.Surface200, uncheckedThumbColor = Mts.Line, uncheckedBorderColor = Mts.Line,
            ),
        )
    }
}

/** Settings, under the small-switches switch: pick a mode, and say what starts one by itself. Shown only while that switch is on. */
@Composable
internal fun ModesSection() {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var state by remember { mutableStateOf(ModeRunner.state(context)) }
    var config by remember { mutableStateOf(ModeRunner.config(context)) }
    var access by remember { mutableStateOf(ModeRunner.hasAccess(context)) }
    var calendarAllowed by remember { mutableStateOf(context.checkSelfPermission(Manifest.permission.READ_CALENDAR) == PackageManager.PERMISSION_GRANTED) }
    var message by remember { mutableStateOf<Int?>(null) }

    // Coming back from Android's settings, the grant may have changed.
    LifecycleResumeEffect(Unit) {
        access = ModeRunner.hasAccess(context)
        calendarAllowed = context.checkSelfPermission(Manifest.permission.READ_CALENDAR) == PackageManager.PERMISSION_GRANTED
        state = ModeRunner.state(context)
        onPauseOrDispose {}
    }

    fun save(next: example.hq.spike.modes.ModeConfig) {
        config = next
        scope.launch { withContext(Dispatchers.IO) { ModeRunner.saveConfig(context, next) }; state = ModeRunner.state(context) }
    }

    Label(stringResource(R.string.modes_section))
    Group {
        Column(Modifier.fillMaxWidth().padding(top = 12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(stringResource(R.string.modes_intro), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(horizontal = 16.dp))
            Text(
                stringResource(R.string.modes_now, stringResource(ModeWords.name(state.mode))),
                style = HqType.BodyBold, color = Mts.Ink, modifier = Modifier.padding(horizontal = 16.dp).semantics { liveRegion = LiveRegionMode.Polite },
            )
            if (!access) {
                Text(stringResource(R.string.modes_access_missing), style = HqType.BodySm, color = Mts.Amber, modifier = Modifier.padding(horizontal = 16.dp))
                Column(Modifier.padding(horizontal = 16.dp)) {
                    CardButton(stringResource(R.string.modes_access_button), filled = true) {
                        runCatching { context.startActivity(Intent(Settings.ACTION_NOTIFICATION_POLICY_ACCESS_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
                    }
                }
            }
            Mode.entries.forEach { m ->
                val selected = state.mode == m
                Row(
                    Modifier.fillMaxWidth().heightIn(min = 64.dp).selectable(selected = selected, role = Role.RadioButton) {
                        scope.launch {
                            val r = withContext(Dispatchers.IO) { ModeRunner.choose(context, m) }
                            message = when (r) {
                                SetResult.Done -> null
                                SetResult.Failed -> R.string.modes_failed
                                SetResult.NoAccess -> R.string.modes_access_missing
                                SetResult.Refused -> R.string.modes_refused
                            }
                            state = ModeRunner.state(context)
                        }
                    }.padding(horizontal = 16.dp, vertical = 8.dp),
                    horizontalArrangement = Arrangement.spacedBy(16.dp), verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(Modifier.weight(1f)) {
                        Text(stringResource(ModeWords.name(m)), style = HqType.BodyBold, color = Mts.Ink)
                        Text(stringResource(ModeWords.detail(m)), style = HqType.BodySm, color = Mts.InkMuted)
                    }
                    if (selected) Icon(HqIcons.Check, null, Modifier.size(24.dp), tint = Mts.BrandGreen)
                }
            }
            message?.let { Text(stringResource(it), style = HqType.BodySm, color = Mts.Amber, modifier = Modifier.padding(horizontal = 16.dp).semantics { liveRegion = LiveRegionMode.Polite }) }
            SwitchLine(stringResource(R.string.modes_calendar_title), stringResource(R.string.modes_calendar_detail), config.calendar) { save(config.copy(calendar = it)) }
            if (config.calendar && !calendarAllowed) {
                Text(stringResource(R.string.modes_calendar_needs_access), style = HqType.BodySm, color = Mts.Amber, modifier = Modifier.padding(horizontal = 16.dp))
            }
            SwitchLine(stringResource(R.string.modes_night_title), stringResource(R.string.modes_night_detail), config.night) { save(config.copy(night = it)) }
            if (config.night) {
                HourStepper(stringResource(R.string.modes_night_start, ModeWords.clock(config.nightStartMin))) { save(config.copy(nightStartMin = ModeWords.step(config.nightStartMin, it))) }
                HourStepper(stringResource(R.string.modes_night_end, ModeWords.clock(config.nightEndMin))) { save(config.copy(nightEndMin = ModeWords.step(config.nightEndMin, it))) }
            }
        }
    }
}

/** A time with a button either side that moves it an hour. */
@Composable
private fun HourStepper(text: String, onStep: (Int) -> Unit) {
    Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(text, style = HqType.Body, color = Mts.Ink, modifier = Modifier.weight(1f))
        Box48(stringResource(R.string.modes_step_back), "\u2212") { onStep(-1) }
        Box48(stringResource(R.string.modes_step_forward), "+") { onStep(1) }
    }
}

@Composable
private fun Box48(description: String, glyph: String, onClick: () -> Unit) {
    androidx.compose.foundation.layout.Box(
        Modifier.size(48.dp).selectable(selected = false, role = Role.Button, onClick = onClick).semantics { contentDescription = description },
        contentAlignment = Alignment.Center,
    ) { Text(glyph, style = HqType.BodyBold, color = Mts.Ink) }
}
