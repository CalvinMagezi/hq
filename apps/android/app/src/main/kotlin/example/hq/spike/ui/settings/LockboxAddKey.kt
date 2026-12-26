package example.hq.spike.ui.settings

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import example.hq.spike.R
import example.hq.spike.data.LockboxAccess
import example.hq.spike.data.LockboxWho
import example.hq.spike.ui.firstrun.PlainField
import example.hq.spike.ui.firstrun.SecretField
import example.hq.spike.ui.inbox.PrimaryButton
import example.hq.spike.ui.secrets.SecretEntryGuard
import example.hq.spike.ui.theme.Mts
import kotlinx.coroutines.launch

// Shapes to copy, the same in every language.
private const val SITE_EXAMPLE = "api.example.com"
private const val HEADER_EXAMPLE = "X-Api-Key"

/**
 * Typing a key or, with [login], a website login. What is typed lives in this composition only, never in saved state, and
 * the window stays out of screenshots while a value is in it.
 */
@Composable
internal fun AddKeySheet(s: SheetScope, login: Boolean) {
    val scope = rememberCoroutineScope()
    var label by remember { mutableStateOf("") }
    var sites by remember { mutableStateOf("") }
    var send by remember { mutableStateOf(if (login) LockboxSend.Typed else LockboxSend.Bearer) }
    var header by remember { mutableStateOf("") }
    var values by remember { mutableStateOf<Map<String, String>>(emptyMap()) }
    var shown by remember { mutableStateOf<Set<String>>(emptySet()) }
    var picks by remember { mutableStateOf<Map<LockboxWho, LockboxAccess>>(emptyMap()) }
    SecretEntryGuard(values.values.any { it.isNotEmpty() })
    val name = LockboxFacts.nameFrom(label, send)
    val replaces = s.box.items.any { it.name == name }
    // A key that is replaced keeps the levels it has, and a login has none.
    val withLevels = !login && !replaces && s.box.callers.isNotEmpty()
    val key = LockboxFacts.newKey(label, sites, send, header, values, s.box, if (withLevels) LockboxLevels.chosen(s.box.callers, picks, key = true) else emptyList())
    val words = mapOf("key" to R.string.lockbox_key, "username" to R.string.lockbox_username, "password" to R.string.lockbox_password)
    LockboxSheetFrame(stringResource(if (login) R.string.lockbox_login_new else R.string.lockbox_add_title), "lockbox-form", s.error, { s.onSheet(null) }, buttons = {
        PrimaryButton(stringResource(if (replaces) R.string.lockbox_replace else R.string.lockbox_save), Modifier.fillMaxWidth().testTag("lockbox-save"), enabled = key != null && !s.busy, busy = s.busy) {
            if (key != null) scope.launch {
                if (s.actions.onAdd(key)) {
                    values = emptyMap()
                    s.onSheet(null)
                }
            }
        }
    }) {
        PlainField(stringResource(R.string.lockbox_label), label, stringResource(R.string.lockbox_label_example), !s.busy, fieldModifier = Modifier.testTag("lockbox-label")) { label = it }
        if (replaces) Said(stringResource(R.string.lockbox_replaces, name), Mts.Amber)
        PlainField(stringResource(R.string.lockbox_sites), sites, SITE_EXAMPLE, !s.busy, fieldModifier = Modifier.testTag("lockbox-sites")) { sites = it }
        Said(stringResource(if (login) R.string.lockbox_site_page_hint else R.string.lockbox_sites_hint))
        if (!login) {
            Head(stringResource(R.string.lockbox_send))
            Lines(LockboxSend.entries.filter { it != LockboxSend.Typed }, framed = true) { way ->
                Radio(stringResource(way.label), way == send, !s.busy) { send = way; values = emptyMap(); shown = emptySet() }
            }
        }
        if (send == LockboxSend.Header) PlainField(stringResource(R.string.lockbox_header), header, HEADER_EXAMPLE, !s.busy, fieldModifier = Modifier.testTag("lockbox-header")) { header = it }
        for (f in send.fields) {
            val said = stringResource(words.getValue(f))
            SecretField(
                label = said, value = values[f].orEmpty(), hint = "", show = f in shown, enabled = !s.busy, fieldModifier = Modifier.testTag("lockbox-$f"),
                showLabel = stringResource(R.string.secret_request_show, said), hideLabel = stringResource(R.string.secret_request_hide, said),
                onShow = { shown = if (f in shown) shown - f else shown + f }, onChange = { values = values + (f to it) },
            )
        }
        Said(stringResource(R.string.lockbox_keeps))
        if (withLevels) LockboxPick(s.box.callers, label.trim(), key = true, picks, !s.busy) { picks = it }
    }
}
