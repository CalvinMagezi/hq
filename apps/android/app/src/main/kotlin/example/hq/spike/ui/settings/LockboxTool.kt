package example.hq.spike.ui.settings

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.data.KnownTool
import example.hq.spike.data.LockboxItem
import example.hq.spike.data.ToolSignIn
import example.hq.spike.ui.firstrun.PlainField
import example.hq.spike.ui.firstrun.SecretField
import example.hq.spike.ui.helpers.OutlineButton
import example.hq.spike.ui.secrets.SecretEntryGuard
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import kotlinx.coroutines.launch

// The shape to copy, the same in every language.
private const val URL_EXAMPLE = "https://mcp.example.com/mcp"

/** How far [LockboxActions.onTool] got. */
internal enum class ToolStep { Failed, SignIn, Open }

/**
 * Connecting a tool that has an MCP server. Its own page opens in the browser. When HQ runs on this phone the browser
 * comes back by itself; from another device the owner pastes the address it stopped at.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun ConnectTool(again: LockboxItem?, known: List<KnownTool>, busy: Boolean, actions: LockboxActions, onClose: () -> Unit) {
    val scope = rememberCoroutineScope()
    var label by remember { mutableStateOf(again?.label.orEmpty()) }
    var url by remember { mutableStateOf("") }
    var onItsOwn by remember { mutableStateOf(true) }
    var ownClient by remember { mutableStateOf(false) }
    var clientId by remember { mutableStateOf("") }
    var secret by remember { mutableStateOf("") }
    var shown by remember { mutableStateOf(false) }
    var step by remember { mutableStateOf<ToolStep?>(null) }
    var address by remember { mutableStateOf("") }
    val name = label.trim()
    SecretEntryGuard(secret.isNotEmpty())
    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp).testTag("tool-form"), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        if (step == ToolStep.Open) {
            Text(stringResource(R.string.lockbox_tool_open, name), style = HqType.BodySm, color = Mts.Ink)
            OutlineButton(stringResource(R.string.close), onClick = onClose)
            return@Column
        }
        if (step == ToolStep.SignIn) {
            Text(stringResource(R.string.lockbox_tool_waiting, name), style = HqType.BodySm, color = Mts.Ink)
            PlainField(stringResource(R.string.lockbox_google_paste), address, "", !busy, fieldModifier = Modifier.testTag("tool-address")) { address = it }
            SignInButtons("tool-go", busy, onClose, stringResource(R.string.lockbox_google_paste_done), address.isNotBlank()) {
                scope.launch { if (actions.onFinishTool(address.trim())) onClose() }
            }
            return@Column
        }
        Text(stringResource(R.string.lockbox_tool_body), style = HqType.BodySm, color = Mts.InkMuted)
        if (again == null) {
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                for (k in known) OutlineButton(k.label, enabled = !busy) { label = k.label; url = k.url }
                OutlineButton(stringResource(R.string.lockbox_tool_other), enabled = !busy) { label = ""; url = "" }
            }
            PlainField(stringResource(R.string.lockbox_tool_name), label, "", !busy, fieldModifier = Modifier.testTag("tool-name")) { label = it }
            PlainField(stringResource(R.string.lockbox_tool_url), url, URL_EXAMPLE, !busy, fieldModifier = Modifier.testTag("tool-url")) { url = it }
            Text(stringResource(R.string.lockbox_tool_url_hint), style = HqType.Caption, color = Mts.InkMuted)
            Tick(stringResource(R.string.lockbox_tool_own), onItsOwn, busy) { onItsOwn = it }
            Tick(stringResource(R.string.lockbox_tool_client), ownClient, busy) { ownClient = it }
            if (ownClient) {
                PlainField(stringResource(R.string.lockbox_google_client), clientId, "", !busy, fieldModifier = Modifier.testTag("tool-client")) { clientId = it }
                val said = stringResource(R.string.lockbox_tool_secret)
                SecretField(
                    label = said, value = secret, hint = "", show = shown, enabled = !busy, fieldModifier = Modifier.testTag("tool-secret"),
                    showLabel = stringResource(R.string.secret_request_show, said), hideLabel = stringResource(R.string.secret_request_hide, said),
                    onShow = { shown = !shown }, onChange = { secret = it },
                )
            }
        }
        val ready = again != null || (name.isNotEmpty() && url.isNotBlank() && (!ownClient || clientId.isNotBlank()))
        SignInButtons("tool-go", busy, onClose, stringResource(R.string.lockbox_tool_go, name.ifEmpty { stringResource(R.string.lockbox_tool_other) }), ready) {
            val s = if (again != null) ToolSignIn(again = again.name)
            else ToolSignIn("", name, url.trim(), if (ownClient) clientId.trim() else "", if (ownClient) secret.trim() else "", onItsOwn)
            scope.launch {
                val got = actions.onTool(s)
                if (got != ToolStep.Failed) {
                    secret = ""
                    step = got
                }
            }
        }
    }
}

@Composable
private fun Tick(words: String, on: Boolean, busy: Boolean, onChange: (Boolean) -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp).toggleable(value = on, enabled = !busy, role = Role.Checkbox, onValueChange = onChange),
        horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(words, style = HqType.BodySm, color = Mts.Ink, modifier = Modifier.weight(1f))
        if (on) Icon(HqIcons.Check, null, Modifier.size(18.dp), tint = Mts.BrandGreen)
    }
}
