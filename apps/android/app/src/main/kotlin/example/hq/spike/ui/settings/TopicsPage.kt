package example.hq.spike.ui.settings

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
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
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.HqServices
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.TopicsConfig
import example.hq.spike.data.setTopicsEnabled
import example.hq.spike.data.topicsConfig
import example.hq.spike.ui.chat.TopicWords
import example.hq.spike.ui.shell.rememberWords
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import kotlinx.coroutines.launch

/**
 * Topics (board T-Life): one switch, and the two times HQ uses, shown and not changed here: they are set on the HQ machine.
 * An HQ that has no topics route says so and offers nothing. [onChanged] runs after the switch moved, so the chat reads itself again.
 */
@Composable
internal fun TopicsPage(onChanged: () -> Unit) {
    val context = LocalContext.current
    val client = remember { HqServices.get(context).client }
    val scope = rememberCoroutineScope()
    val w = rememberWords()
    var config by remember { mutableStateOf<TopicsConfig?>(null) }
    var asked by remember { mutableStateOf(false) }
    var failed by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var reload by remember { mutableStateOf(0) }
    LaunchedEffect(reload) {
        try { config = client.topicsConfig(); failed = false } catch (e: HqUnavailable) { failed = true }
        asked = true
    }
    Page {
        val c = config
        if (c != null) {
            Group {
                SwitchRow(c.enabled, !busy) { on ->
                    scope.launch {
                        busy = true
                        failed = false
                        try { config = client.setTopicsEnabled(on); onChanged() } catch (e: HqUnavailable) { failed = true }
                        busy = false
                    }
                }
            }
            Group {
                ValueRow(R.string.topic_set_fold_after, R.string.topic_set_fold_after_line, TopicWords.foldAfter(w, c.foldAfterMinutes))
                Divider()
                ValueRow(R.string.topic_set_settle_after, R.string.topic_set_settle_after_line, TopicWords.settleAfter(w, c.settleAfterDays))
            }
            Text(stringResource(R.string.topic_set_note), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(start = 16.dp, top = 12.dp, end = 16.dp))
        } else if (asked && !failed) {
            Text(stringResource(R.string.topic_set_unavailable), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(start = 16.dp, top = 12.dp, end = 16.dp))
        }
        if (failed) Text(stringResource(if (config == null) R.string.topic_set_load_failed else R.string.topic_set_failed), style = HqType.BodySm, color = Mts.Amber, modifier = Modifier.padding(start = 16.dp, top = 12.dp, end = 16.dp).semantics { liveRegion = LiveRegionMode.Polite })
        // A read that failed has no values to show: Try again.
        if (asked && config == null && failed) TryAgain { asked = false; reload++ }
    }
}

@Composable
private fun SwitchRow(on: Boolean, enabled: Boolean, onToggle: (Boolean) -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 64.dp).toggleable(value = on, enabled = enabled, role = Role.Switch, onValueChange = onToggle).padding(horizontal = 16.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(16.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(stringResource(R.string.topic_set_switch), style = HqType.BodyBold, color = Mts.Ink)
            Text(stringResource(R.string.topic_set_switch_line), style = HqType.BodySm, color = Mts.InkMuted)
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

@Composable
private fun ValueRow(title: Int, line: Int, value: String) {
    Row(Modifier.fillMaxWidth().heightIn(min = 64.dp).padding(horizontal = 16.dp, vertical = 8.dp), horizontalArrangement = Arrangement.spacedBy(16.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Text(stringResource(title), style = HqType.BodyBold, color = Mts.Ink)
            Text(stringResource(line), style = HqType.BodySm, color = Mts.InkMuted)
        }
        Text(value, style = HqType.BodyBold, color = Mts.Ink)
    }
}
