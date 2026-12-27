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
import example.hq.spike.R
import example.hq.spike.download.DlState
import example.hq.spike.download.DownloadRules
import example.hq.spike.download.Downloads
import example.hq.spike.download.perform
import example.hq.spike.measure.Counter
import example.hq.spike.measure.Counters
import example.hq.spike.ui.download.DownloadDialogs
import example.hq.spike.ui.download.DownloadRow
import example.hq.spike.ui.shell.ConfirmCopy
import example.hq.spike.ui.shell.ConfirmDialog
import example.hq.spike.ui.shell.rememberWords
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import example.hq.spike.voice.VoiceEngines
import example.hq.spike.voice.VoiceModels

/** The switch for loading the model ahead of the tap. */
@Composable
private fun KeepReadyRow() {
    val context = LocalContext.current
    var on by remember { mutableStateOf(VoiceEngines.keepReady(context)) }
    val toggle: (Boolean) -> Unit = { now -> on = now; VoiceEngines.setKeepReady(context, now) }
    Row(
        Modifier.fillMaxWidth().heightIn(min = 64.dp).toggleable(value = on, role = Role.Switch, onValueChange = toggle).padding(horizontal = 20.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(16.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(stringResource(R.string.speech_keep_ready), style = HqType.BodyBold, color = Mts.Ink)
            Text(stringResource(R.string.speech_keep_ready_detail), style = HqType.BodySm, color = Mts.InkMuted)
        }
        Switch(
            checked = on,
            onCheckedChange = null,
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
}

/** The "Speech model" section of Phone assistant: what it is, where it came from, what it cost in mobile data, and Delete. Before the download it offers it. */
@Composable
internal fun SpeechSection(ui: SettingsUi, actions: SettingsActions) {
    val context = LocalContext.current
    val w = rememberWords()
    var askVoice by remember { mutableStateOf(false) }
    Column {
        if (ui.speechBytes >= 0) {
            val paid = Counters.get(context).snapshot().current.slot(Counter.DataSpeechModel, 0)
            val rows = buildList {
                add(FactRow(stringResource(R.string.speech_on_phone), w.s(R.string.dl_mb, DownloadRules.sizeMb(ui.speechBytes))))
                if (ui.talkVoiceBytes > 0) add(FactRow(stringResource(R.string.talk_voice), w.s(R.string.dl_mb, DownloadRules.sizeMb(ui.talkVoiceBytes))))
                add(FactRow(stringResource(R.string.speech_language), stringResource(R.string.speech_language_value)))
                add(FactRow(stringResource(R.string.speech_from), stringResource(R.string.speech_from_value)))
                if (paid > 0) add(FactRow(stringResource(R.string.speech_data), w.s(R.string.speech_data_value, DownloadRules.usedMb(paid))))
            }
            Facts(rows)
            KeepReadyRow()
            Text(stringResource(R.string.speech_note), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(start = 20.dp, top = 12.dp, end = 20.dp))
            Column(Modifier.padding(horizontal = 16.dp, vertical = 12.dp)) {
                if (ui.talkVoiceBytes > 0) CardButton(stringResource(R.string.talk_voice_delete_act), false) { askVoice = true }
                CardButton(stringResource(R.string.speech_delete_act), false) { actions.onAskDeleteSpeech(true) }
            }
            if (askVoice) ConfirmDialog(ConfirmCopy.deleteTalkVoice(context), { askVoice = false }, { askVoice = false; actions.onDeleteTalkVoice() })
        } else {
            val item = remember { VoiceModels(context.applicationContext).item() }
            val dl = ui.downloads[item.id] ?: DlState.Ready
            DownloadRow(item, dl, { op -> Downloads.engine(context, item).perform(op) })
            DownloadDialogs(item, dl) { Downloads.get(item.id) }
        }
    }
}
