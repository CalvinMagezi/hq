package example.hq.spike.ui.settings

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import example.hq.spike.R
import example.hq.spike.data.HqServices
import example.hq.spike.data.SinkInfo
import example.hq.spike.ui.shell.rememberLeaveTyped
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import kotlinx.coroutines.launch
import example.hq.spike.data.suiteAddPeerSink
import example.hq.spike.data.suiteCheckSink
import example.hq.spike.data.suiteSinks
import example.hq.spike.ui.theme.HqKeyboard

/**
 * Cold storage on the Backup page: the stores ("sinks" in HQ's code) that keep sealed originals away from this phone, whether each
 * answers now, a way to add one kept by a paired machine, and a check that a store still opens. A folder needs Android's folder
 * picker, so that kind is made on a computer. The recovery code is shown once when a store is made ([StoreMaker] holds it until it
 * is written down) and typed again for a check; nothing keeps it after that.
 */
@Composable
internal fun ColdStorageCard() {
    val client = HqServices.get(LocalContext.current).client
    val scope = rememberCoroutineScope()
    var sinks by remember { mutableStateOf<Result<List<SinkInfo>>?>(null) }
    var version by remember { mutableIntStateOf(0) }
    LaunchedEffect(version) {
        // A list already on screen stays there while it is read again.
        if (sinks?.isSuccess != true) sinks = null
        sinks = runCatching { client.suiteSinks() }
    }
    var adding by remember { mutableStateOf(false) }
    val maker = StoreMaker.shared
    val making by maker.state.collectAsStateWithLifecycle()
    var checking by remember { mutableStateOf<SinkInfo?>(null) }
    var result by remember { mutableStateOf<String?>(null) }

    Label(stringResource(R.string.cold_title))
    Group {
        Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(stringResource(R.string.cold_explain), style = HqType.BodySm, color = Mts.InkMuted)
            val list = sinks?.getOrNull()
            when {
                sinks == null -> Text(stringResource(R.string.cold_loading), style = HqType.BodySm, color = Mts.InkMuted)
                list == null -> {
                    Text(stringResource(R.string.cold_unavailable), style = HqType.BodySm, color = Mts.InkMuted)
                    InsetLink(stringResource(R.string.settings_try_again)) { version++ }
                }
                list.isEmpty() -> Text(stringResource(R.string.cold_empty), style = HqType.Body, color = Mts.Ink)
                else -> list.forEach { sink ->
                    Row(Modifier.fillMaxWidth().heightIn(min = 48.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Column(Modifier.weight(1f)) {
                            Text(sink.id, style = HqType.BodyBold, color = Mts.Ink)
                            val kind = stringResource(if (sink.kind == "peer") R.string.cold_kind_peer else R.string.cold_kind_folder)
                            val state = stringResource(if (sink.reachable) R.string.cold_reachable else R.string.cold_unreachable)
                            Text("$kind · $state", style = HqType.BodySm, color = Mts.InkMuted)
                        }
                        TextButton({ checking = sink }, Modifier.heightIn(min = 48.dp)) { Text(stringResource(R.string.cold_check), style = HqType.BodyBold, color = Mts.BrandBlue) }
                    }
                }
            }
            result?.let { Text(it, style = HqType.BodySm, color = Mts.Ink) }
            InsetLink(stringResource(R.string.cold_add)) { maker.clearFailure(); adding = true }
        }
    }

    if (adding) {
        var name by remember { mutableStateOf("") }
        var addr by remember { mutableStateOf("127.0.0.1:5700") }
        val busy = making is StoreMaker.State.Making
        val leave = rememberLeaveTyped(name.isNotBlank(), busy) { adding = false }
        AlertDialog(
            onDismissRequest = leave,
            title = { Text(stringResource(R.string.cold_add_title), style = HqType.BodyBold, color = Mts.Ink) },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedTextField(name, { name = it.lowercase(); maker.clearFailure() }, label = { Text(stringResource(R.string.cold_name)) }, singleLine = true, modifier = Modifier.fillMaxWidth(), keyboardOptions = HqKeyboard.Plain)
                    OutlinedTextField(addr, { addr = it; maker.clearFailure() }, label = { Text(stringResource(R.string.cold_addr)) }, singleLine = true, modifier = Modifier.fillMaxWidth(), keyboardOptions = HqKeyboard.Address)
                    Text(stringResource(R.string.cold_addr_hint), style = HqType.Caption, color = Mts.InkMuted)
                    if (making is StoreMaker.State.Failed) Text(stringResource(R.string.cold_failed), style = HqType.BodySm, color = Mts.InkMuted)
                }
            },
            confirmButton = {
                TextButton(
                    onClick = { maker.make(name.trim()) { client.suiteAddPeerSink(name.trim(), addr.trim()) } },
                    enabled = !busy && name.isNotBlank() && addr.isNotBlank(),
                    modifier = Modifier.heightIn(min = 48.dp),
                ) { Text(stringResource(R.string.cold_make), style = HqType.BodyBold, color = Mts.BrandBlue) }
            },
            dismissButton = { TextButton(leave, Modifier.heightIn(min = 48.dp)) { Text(stringResource(R.string.cold_cancel), style = HqType.BodyBold, color = Mts.InkMuted) } },
            containerColor = Mts.Surface100,
        )
    }

    (making as? StoreMaker.State.Made)?.let { made ->
        LaunchedEffect(made) { adding = false; version++ }
        AlertDialog(
            onDismissRequest = {},
            title = { Text(stringResource(R.string.cold_code_title, made.name), style = HqType.BodyBold, color = Mts.Ink) },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    // Whole at any text size: the code breaks at its dashes rather than running off the edge.
                    Text(made.code, style = HqType.BodyBold, color = Mts.Ink, fontFamily = FontFamily.Monospace)
                    Text(stringResource(R.string.cold_code_body), style = HqType.BodySm, color = Mts.InkMuted)
                }
            },
            confirmButton = { TextButton({ maker.writtenDown() }, Modifier.heightIn(min = 48.dp)) { Text(stringResource(R.string.cold_code_done), style = HqType.BodyBold, color = Mts.BrandBlue) } },
            containerColor = Mts.Surface100,
        )
    }

    checking?.let { sink ->
        var code by remember(sink) { mutableStateOf("") }
        var failed by remember(sink) { mutableStateOf(false) }
        var busy by remember(sink) { mutableStateOf(false) }
        val leave = rememberLeaveTyped(code.isNotBlank(), busy) { checking = null }
        AlertDialog(
            onDismissRequest = leave,
            title = { Text(stringResource(R.string.cold_check_title, sink.id), style = HqType.BodyBold, color = Mts.Ink) },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedTextField(code, { code = it.uppercase(); failed = false }, label = { Text(stringResource(R.string.cold_code_label)) }, singleLine = true, modifier = Modifier.fillMaxWidth(), keyboardOptions = HqKeyboard.Code)
                    if (failed) Text(stringResource(R.string.cold_check_failed), style = HqType.BodySm, color = Mts.InkMuted)
                }
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        busy = true
                        result = null
                        scope.launch {
                            runCatching { client.suiteCheckSink(sink.id, code.trim()) }
                                .onSuccess { r -> result = r.text; checking = null }
                                .onFailure { failed = true; busy = false }
                        }
                    },
                    enabled = !busy && code.isNotBlank(),
                    modifier = Modifier.heightIn(min = 48.dp),
                ) { Text(stringResource(R.string.cold_check_run), style = HqType.BodyBold, color = Mts.BrandBlue) }
            },
            dismissButton = { TextButton(leave, Modifier.heightIn(min = 48.dp)) { Text(stringResource(R.string.cold_cancel), style = HqType.BodyBold, color = Mts.InkMuted) } },
            containerColor = Mts.Surface100,
        )
    }
}

/** A word that acts, in line with the text above it: 48 dp to touch, no inset of its own. */
@Composable
private fun InsetLink(text: String, onClick: () -> Unit) {
    Box(Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(role = Role.Button, onClick = onClick), contentAlignment = Alignment.CenterStart) {
        Text(text, style = HqType.BodyBold, color = Mts.BrandBlue)
    }
}
