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
import example.hq.spike.data.KnownTool
import example.hq.spike.data.LockboxAccess
import example.hq.spike.data.LockboxItem
import example.hq.spike.data.LockboxWho
import example.hq.spike.data.ToolSignIn
import example.hq.spike.ui.firstrun.PlainField
import example.hq.spike.ui.firstrun.SecretField
import example.hq.spike.ui.helpers.OutlineButton
import example.hq.spike.ui.inbox.PrimaryButton
import example.hq.spike.ui.secrets.SecretEntryGuard
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.theme.Mts
import kotlinx.coroutines.launch

// The shape to copy, the same in every language.
private const val URL_EXAMPLE = "https://mcp.example.com/mcp"

/** How far [LockboxActions.onTool] got. */
internal enum class ToolStep { Failed, SignIn, Open }

/**
 * Connecting a tool that has an MCP server: one HQ knows ([known]) with nothing to type, any other by its address, or one
 * that is there ([again]) once more. Its own page opens in the browser, and the Lockbox notices by itself when it is
 * done. From another device the owner can paste the address it stopped at.
 */
@Composable
internal fun ConnectTool(s: SheetScope, again: LockboxItem?, known: KnownTool?) {
    val scope = rememberCoroutineScope()
    var label by remember { mutableStateOf(again?.label ?: known?.label.orEmpty()) }
    var url by remember { mutableStateOf(known?.url.orEmpty()) }
    var onItsOwn by remember { mutableStateOf(true) }
    var ownClient by remember { mutableStateOf(false) }
    var clientId by remember { mutableStateOf("") }
    var secret by remember { mutableStateOf("") }
    var shown by remember { mutableStateOf(false) }
    var step by remember { mutableStateOf<ToolStep?>(null) }
    var picks by remember { mutableStateOf<Map<LockboxWho, LockboxAccess>>(emptyMap()) }
    val name = label.trim()
    val close = { s.onSheet(null) }
    val typing = again == null && known == null
    val ready = again != null || (name.isNotEmpty() && url.isNotBlank() && (!ownClient || clientId.isNotBlank()))
    fun go() {
        val signIn = if (again != null) ToolSignIn(again = again.name)
        else ToolSignIn("", name, url.trim(), if (ownClient) clientId.trim() else "", if (ownClient) secret.trim() else "", onItsOwn, LockboxLevels.chosen(s.box.callers, picks, key = false))
        scope.launch {
            val got = s.actions.onTool(signIn)
            if (got != ToolStep.Failed) {
                secret = ""
                step = got
            }
        }
    }
    SecretEntryGuard(secret.isNotEmpty())
    val title = if (typing) stringResource(R.string.lockbox_tool) else stringResource(R.string.lockbox_connect_one, name)
    LockboxSheetFrame(title, "tool-form", s.error, close, mark = if (typing) null else ({ ToolMark(name) }), buttons = {
        when (step) {
            ToolStep.Open -> PrimaryButton(stringResource(R.string.close), Modifier.fillMaxWidth(), onClick = close)
            ToolStep.SignIn -> OutlineButton(stringResource(R.string.spend_cancel), Modifier.fillMaxWidth(), enabled = !s.busy, onClick = close)
            else -> PrimaryButton(if (name.isEmpty()) stringResource(R.string.lockbox_tool_go_unnamed) else stringResource(R.string.lockbox_tool_go, name), Modifier.fillMaxWidth().testTag("tool-go"), enabled = ready && !s.busy, busy = s.busy, onClick = ::go)
        }
    }) {
        if (step == ToolStep.Open) {
            Said(stringResource(R.string.lockbox_tool_open, name), Mts.Ink)
            return@LockboxSheetFrame
        }
        if (step == ToolStep.SignIn) {
            Waiting(s, stringResource(R.string.lockbox_tool_waiting, name), stringResource(R.string.lockbox_tool_go, name), "tool") { s.actions.onFinishTool(it) }
            return@LockboxSheetFrame
        }
        Said(if (typing) stringResource(R.string.lockbox_tool_body) else stringResource(R.string.lockbox_connect_body, name))
        if (typing) {
            PlainField(stringResource(R.string.lockbox_tool_name), label, "", !s.busy, fieldModifier = Modifier.testTag("tool-name")) { label = it }
            PlainField(stringResource(R.string.lockbox_tool_url), url, URL_EXAMPLE, !s.busy, fieldModifier = Modifier.testTag("tool-url")) { url = it }
            Said(stringResource(R.string.lockbox_tool_url_hint))
            Tick(stringResource(R.string.lockbox_tool_client), ownClient, !s.busy) { ownClient = it }
            if (ownClient) {
                PlainField(stringResource(R.string.lockbox_google_client), clientId, "", !s.busy, fieldModifier = Modifier.testTag("tool-client")) { clientId = it }
                val said = stringResource(R.string.lockbox_tool_secret)
                SecretField(
                    label = said, value = secret, hint = "", show = shown, enabled = !s.busy, fieldModifier = Modifier.testTag("tool-secret"),
                    showLabel = stringResource(R.string.secret_request_show, said), hideLabel = stringResource(R.string.secret_request_hide, said),
                    onShow = { shown = !shown }, onChange = { secret = it },
                )
            }
        }
        if (again == null) {
            LockboxPick(s.box.callers, name, key = false, picks, !s.busy) { picks = it }
            Tick(stringResource(R.string.lockbox_tool_own), onItsOwn, !s.busy) { onItsOwn = it }
        }
    }
}

/** While the owner signs in at the tool: the way back there, and for a browser on another device a line for the address it stopped at. */
@Composable
internal fun Waiting(s: SheetScope, words: String, openAgain: String, tag: String, onFinish: suspend (String) -> Boolean) {
    val scope = rememberCoroutineScope()
    var address by remember { mutableStateOf("") }
    Said(words, Mts.Ink)
    OutlineButton(openAgain, Modifier.fillMaxWidth(), enabled = !s.busy, onClick = s.actions.onOpenAgain)
    PlainField(stringResource(R.string.lockbox_google_paste), address, "", !s.busy, fieldModifier = Modifier.testTag("$tag-address")) { address = it }
    if (address.isNotBlank()) PrimaryButton(stringResource(R.string.lockbox_google_paste_done), Modifier.fillMaxWidth().testTag("$tag-finish"), enabled = !s.busy, busy = s.busy) { scope.launch { onFinish(address.trim()) } }
}
