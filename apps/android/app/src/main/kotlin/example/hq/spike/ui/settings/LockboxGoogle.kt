package example.hq.spike.ui.settings

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.selectable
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
import example.hq.spike.data.GoogleSignIn
import example.hq.spike.ui.firstrun.PlainField
import example.hq.spike.ui.firstrun.SecretField
import example.hq.spike.ui.helpers.OutlineButton
import example.hq.spike.ui.inbox.PrimaryButton
import example.hq.spike.ui.secrets.SecretEntryGuard
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import kotlinx.coroutines.launch

// The shape to copy, the same in every language.
private const val CLIENT_EXAMPLE = "1234-abc.apps.googleusercontent.com"

internal fun openWeb(context: Context, url: String) {
    runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
}

/**
 * Signing in to Google with the owner's own client. Google opens in the browser. When HQ runs on this phone the browser
 * comes back by itself; from another device the owner pastes the address it stopped at.
 */
@Composable
internal fun ConnectGoogle(again: String, hasClient: Boolean, busy: Boolean, actions: LockboxActions, onClose: () -> Unit) {
    val scope = rememberCoroutineScope()
    var clientId by remember { mutableStateOf("") }
    var secret by remember { mutableStateOf("") }
    var shown by remember { mutableStateOf(false) }
    var save by remember { mutableStateOf(true) }
    var waiting by remember { mutableStateOf(false) }
    var address by remember { mutableStateOf("") }
    SecretEntryGuard(clientId.isNotEmpty() || secret.isNotEmpty())
    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp).testTag("google-form"), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        if (waiting) {
            Text(stringResource(R.string.lockbox_google_waiting), style = HqType.BodySm, color = Mts.Ink)
            PlainField(stringResource(R.string.lockbox_google_paste), address, "", !busy, fieldModifier = Modifier.testTag("google-address")) { address = it }
            SignInButtons("google-go", busy, onClose, stringResource(R.string.lockbox_google_paste_done), address.isNotBlank()) {
                scope.launch { if (actions.onFinishGoogle(address.trim())) onClose() }
            }
            return@Column
        }
        Text(stringResource(R.string.lockbox_google_body), style = HqType.BodySm, color = Mts.InkMuted)
        PlainField(stringResource(R.string.lockbox_google_client), clientId, CLIENT_EXAMPLE, !busy, fieldModifier = Modifier.testTag("google-client")) { clientId = it }
        Text(stringResource(if (hasClient) R.string.lockbox_google_client_kept else R.string.lockbox_google_client_hint), style = HqType.Caption, color = Mts.InkMuted)
        val needsSecret = LockboxFacts.needsClientSecret(clientId)
        if (needsSecret) {
            val said = stringResource(R.string.lockbox_google_secret)
            SecretField(
                label = said, value = secret, hint = "", show = shown, enabled = !busy, fieldModifier = Modifier.testTag("google-secret"),
                showLabel = stringResource(R.string.secret_request_show, said), hideLabel = stringResource(R.string.secret_request_hide, said),
                onShow = { shown = !shown }, onChange = { secret = it },
            )
        }
        Text(stringResource(R.string.lockbox_google_reach), style = HqType.BodySmBold, color = Mts.Ink)
        for ((value, words) in listOf(true to R.string.lockbox_google_save, false to R.string.lockbox_google_read)) {
            Row(
                Modifier.fillMaxWidth().heightIn(min = 48.dp).selectable(selected = value == save, enabled = !busy, role = Role.RadioButton) { save = value },
                horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(stringResource(words), style = HqType.BodySm, color = Mts.Ink, modifier = Modifier.weight(1f))
                if (value == save) Icon(HqIcons.Check, null, Modifier.size(18.dp), tint = Mts.BrandGreen)
            }
        }
        val ready = if (clientId.isBlank()) hasClient else !needsSecret || secret.isNotBlank()
        SignInButtons("google-go", busy, onClose, stringResource(R.string.lockbox_google_go), ready) {
            val s = GoogleSignIn(again, clientId.trim(), secret.trim(), save)
            scope.launch {
                if (actions.onGoogle(s)) {
                    clientId = ""
                    secret = ""
                    waiting = true
                }
            }
        }
    }
}

@Composable
internal fun SignInButtons(tag: String, busy: Boolean, onClose: () -> Unit, go: String, ready: Boolean, onGo: () -> Unit) {
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        OutlineButton(stringResource(R.string.spend_cancel), enabled = !busy, onClick = onClose)
        PrimaryButton(go, Modifier.testTag(tag), enabled = ready && !busy, busy = busy) { onGo() }
    }
}
