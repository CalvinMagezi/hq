package example.hq.spike.ui.settings

import android.content.Context
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.clickable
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
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.LifecycleResumeEffect
import example.hq.spike.R
import example.hq.spike.data.GoogleSignIn
import example.hq.spike.data.HqClient
import example.hq.spike.data.HqServices
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.LockboxItem
import example.hq.spike.data.LockboxPermission
import example.hq.spike.data.LockboxState
import example.hq.spike.data.NewLockboxKey
import example.hq.spike.data.ToolSignIn
import example.hq.spike.data.connectGoogle
import example.hq.spike.data.connectTool
import example.hq.spike.data.finishGoogle
import example.hq.spike.data.finishTool
import example.hq.spike.data.importLogins
import example.hq.spike.data.lockbox
import example.hq.spike.data.putLockboxKey
import example.hq.spike.data.removeLockboxKey
import example.hq.spike.data.shutLockbox
import example.hq.spike.data.switchLockboxKey
import example.hq.spike.data.takeBackLockbox
import example.hq.spike.ui.firstrun.PlainField
import example.hq.spike.ui.firstrun.SecretField
import example.hq.spike.ui.helpers.OutlineButton
import example.hq.spike.ui.inbox.PrimaryButton
import example.hq.spike.ui.secrets.SecretEntryGuard
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.shell.rememberWords
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.io.InputStream
import java.time.Instant
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private val Small = HqType.Caption.copy(fontSize = 13.sp, lineHeight = 18.sp)

// Shapes to copy, the same in every language.
private const val SITE_EXAMPLE = "api.example.com"
private const val HEADER_EXAMPLE = "X-Api-Key"

private const val LOGINS_FILE_MAX = 2 * 1024 * 1024

/** What the owner can do on the page. Each change answers whether HQ took it. */
internal class LockboxActions(
    val onAdd: suspend (NewLockboxKey) -> Boolean,
    val onRemove: (String) -> Unit,
    val onSwitch: (String, Boolean) -> Unit,
    val onShut: (Boolean) -> Unit,
    val onTakeBack: (LockboxPermission) -> Unit,
    val onRetry: () -> Unit,
    /** Begins a sign-in and opens Google; whether it got that far. */
    val onGoogle: suspend (GoogleSignIn) -> Boolean = { false },
    val onFinishGoogle: suspend (String) -> Boolean = { false },
    /** The same for another tool, which may want no sign-in at all. */
    val onTool: suspend (ToolSignIn) -> ToolStep = { ToolStep.Failed },
    val onFinishTool: suspend (String) -> Boolean = { false },
    /** Lets the owner pick the file a password manager exported. */
    val onImport: () -> Unit = {},
)

/** Settings, Lockbox: the owner's keys for online tools, who else may use them and what did. The same page as the web's. */
@Composable
internal fun LockboxPage() {
    val context = LocalContext.current
    val client = remember { HqServices.get(context).client }
    val scope = rememberCoroutineScope()
    val failed = stringResource(R.string.memory_action_failed)
    var box by remember { mutableStateOf<LockboxState?>(null) }
    var unread by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }

    suspend fun load() {
        unread = false
        try { box = client.lockbox() } catch (e: HqUnavailable) { unread = box == null }
    }
    suspend fun change(run: suspend HqClient.() -> LockboxState): Boolean {
        if (busy) return false
        busy = true
        error = null
        return try {
            box = client.run()
            true
        } catch (e: HqUnavailable) {
            error = e.serverMessage ?: failed
            false
        } finally {
            busy = false
        }
    }
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) scope.launch {
            val csv = withContext(Dispatchers.IO) { readLogins(context, uri) }
            if (csv == null) error = failed else change { importLogins(csv) }
        }
    }
    LaunchedEffect(Unit) { load() }
    // The owner comes back from Google's page in the browser: what it put in is read then.
    LifecycleResumeEffect(Unit) {
        scope.launch { if (box != null) load() }
        onPauseOrDispose {}
    }
    LockboxContent(
        box, unread, busy, error,
        LockboxActions(
            onAdd = { key -> change { putLockboxKey(key) } },
            onRemove = { name -> scope.launch { change { removeLockboxKey(name) } } },
            onSwitch = { name, on -> scope.launch { change { switchLockboxKey(name, on) } } },
            onShut = { shut -> scope.launch { change { shutLockbox(shut) } } },
            onTakeBack = { p -> scope.launch { change { takeBackLockbox(p) } } },
            onRetry = { scope.launch { load() } },
            onGoogle = { s ->
                error = null
                try {
                    openWeb(context, client.connectGoogle(s))
                    true
                } catch (e: HqUnavailable) {
                    error = e.serverMessage ?: failed
                    false
                }
            },
            onFinishGoogle = { address -> change { finishGoogle(address) } },
            onTool = { s ->
                error = null
                busy = true
                try {
                    val url = client.connectTool(s)
                    if (url == null) ToolStep.Open
                    else {
                        openWeb(context, url)
                        ToolStep.SignIn
                    }
                } catch (e: HqUnavailable) {
                    error = e.serverMessage ?: failed
                    ToolStep.Failed
                } finally {
                    busy = false
                }
            },
            onFinishTool = { address -> change { finishTool(address) } },
            // File apps name a CSV in several ways.
            onImport = { pick.launch(arrayOf("text/*", "application/csv", "application/vnd.ms-excel", "application/octet-stream")) },
        ),
    )
}

/** The picked file's text, or null when it cannot be read or is far larger than a list of logins. */
private fun readLogins(context: Context, uri: Uri): String? = try {
    context.contentResolver.openInputStream(uri)?.use { it.readNBytesUpTo(LOGINS_FILE_MAX + 1) }?.takeIf { it.size <= LOGINS_FILE_MAX }?.toString(Charsets.UTF_8)
} catch (e: IOException) {
    null
} catch (e: SecurityException) {
    null
}

/** `InputStream.readNBytes` needs Android 13. */
private fun InputStream.readNBytesUpTo(max: Int): ByteArray {
    val out = ByteArrayOutputStream()
    val piece = ByteArray(8 * 1024)
    while (out.size() < max) {
        val n = read(piece, 0, minOf(piece.size, max - out.size()))
        if (n < 0) break
        out.write(piece, 0, n)
    }
    return out.toByteArray()
}

/** The page drawn from what was read; tested without a server. */
@Composable
internal fun LockboxContent(box: LockboxState?, unread: Boolean, busy: Boolean, error: String?, actions: LockboxActions, now: Instant = Instant.now()) {
    val w = rememberWords()
    var adding by remember { mutableStateOf(false) }
    // The Google sign-in being made: a name to renew, empty for a new one.
    var google by remember { mutableStateOf<String?>(null) }
    // The same for another tool.
    var tool by remember { mutableStateOf<String?>(null) }
    Page {
        Words(stringResource(R.string.lockbox_intro))
        if (box == null) {
            if (unread) {
                Words(stringResource(R.string.lockbox_load_failed), warn = true)
                Under { OutlineButton(stringResource(R.string.settings_try_again), onClick = actions.onRetry) }
            } else Words(stringResource(R.string.settings_loading))
            return@Page
        }
        if (error != null) Words(error, warn = true)
        if (box.shut) {
            Words(stringResource(R.string.lockbox_is_shut), warn = true)
            Words(stringResource(R.string.lockbox_is_shut_body))
            Under { PrimaryButton(stringResource(R.string.lockbox_open), enabled = !busy) { actions.onShut(false) } }
        } else if (box.trouble != null) Words(box.trouble, warn = true)

        Label(stringResource(R.string.lockbox_items))
        val keys = box.items.filterNot { it.login }
        if (keys.isEmpty()) Words(stringResource(R.string.lockbox_empty))
        else Group {
            keys.forEachIndexed { i, item ->
                if (i > 0) Divider()
                ItemRow(item, busy, actions, onAgain = { if (item.isTool) { google = null; tool = item.name } else { tool = null; google = item.name } })
            }
        }
        if (adding) AddKey(box, busy, onAdd = { key -> actions.onAdd(key).also { if (it) adding = false } }, onCancel = { adding = false })
        val signIn = google
        val connect = tool
        if (connect != null) {
            key(connect) { ConnectTool(box.items.firstOrNull { it.name == connect }, box.knownTools, busy, actions, onClose = { tool = null }) }
        } else if (signIn != null) {
            ConnectGoogle(signIn, box.items.any { it.isGoogle }, busy, actions, onClose = { google = null })
        } else if (!adding) {
            Under { OutlineButton(stringResource(R.string.lockbox_google), Modifier.testTag("lockbox-google"), enabled = !busy) { google = "" } }
            Under { OutlineButton(stringResource(R.string.lockbox_tool), Modifier.testTag("lockbox-tool"), enabled = !busy) { tool = "" } }
            Under { OutlineButton(stringResource(R.string.lockbox_add), Modifier.testTag("lockbox-add"), enabled = !busy) { adding = true } }
        }

        Logins(box, busy, actions)

        if (box.permissions.isNotEmpty()) {
            Label(stringResource(R.string.lockbox_who))
            Group {
                box.permissions.forEachIndexed { i, p ->
                    if (i > 0) Divider()
                    Line(p.whoName, stringResource(if (p.mayChange) R.string.lockbox_may_change else R.string.lockbox_may_read, box.labelOf(p.item))) {
                        OutlineButton(stringResource(R.string.grants_revoke), enabled = !busy, color = Mts.Danger) { actions.onTakeBack(p) }
                    }
                }
            }
        }
        if (box.uses.isNotEmpty()) {
            Label(stringResource(R.string.lockbox_uses))
            Group {
                box.uses.forEachIndexed { i, u ->
                    if (i > 0) Divider()
                    Line(box.labelOf(u.item), LockboxFacts.useLine(w, u, now)) {}
                }
            }
        }
        if (!box.shut && box.items.isNotEmpty()) Under { OutlineButton(stringResource(R.string.lockbox_shut_now), enabled = !busy, color = Mts.Danger) { actions.onShut(true) } }
    }
}

/** Logins HQ types into their own sites, and the way to bring them in. */
@Composable
private fun Logins(box: LockboxState, busy: Boolean, actions: LockboxActions) {
    var find by remember { mutableStateOf("") }
    Label(stringResource(R.string.lockbox_logins))
    Words(stringResource(R.string.lockbox_logins_body))
    box.imported?.let {
        Words(stringResource(R.string.lockbox_imported, it.added.toString(), it.changed.toString(), it.same.toString(), it.leftOut.toString()))
        Words(stringResource(R.string.lockbox_import_delete), warn = true)
    }
    if (box.items.count { it.login } > LockboxFacts.LOGINS_SHOWN) {
        Column(Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) {
            PlainField(stringResource(R.string.lockbox_find), find, "", true, fieldModifier = Modifier.testTag("lockbox-find")) { find = it }
        }
    }
    val found = LockboxFacts.logins(box, find)
    if (found.isNotEmpty()) Group {
        found.take(LockboxFacts.LOGINS_SHOWN).forEachIndexed { i, item ->
            if (i > 0) Divider()
            ItemRow(item, busy, actions, onAgain = {})
        }
    }
    val more = found.size - LockboxFacts.LOGINS_SHOWN
    if (more > 0) Words(stringResource(R.string.lockbox_find_more, more.toString()))
    Words(stringResource(R.string.lockbox_import_body))
    Under { OutlineButton(stringResource(R.string.lockbox_import), Modifier.testTag("lockbox-import"), enabled = !busy) { actions.onImport() } }
}

/** A key by what the owner calls it, where it goes, and its two switches. Removing asks once more, since a key that is gone has to be typed again. */
@Composable
private fun ItemRow(item: LockboxItem, busy: Boolean, actions: LockboxActions, onAgain: () -> Unit) {
    var removing by remember(item.name) { mutableStateOf(false) }
    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 10.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(item.label, style = HqType.BodyBold, color = Mts.Ink)
        if (item.account.isNotEmpty()) Text(item.account, style = Small, color = Mts.InkMuted)
        Text(stringResource(if (item.login) R.string.lockbox_only_on else R.string.lockbox_only_to, item.sites.joinToString(", ")), style = Small, color = Mts.InkMuted)
        if (!item.on) Text(stringResource(R.string.lockbox_off), style = Small, color = Mts.Amber)
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            if (removing) {
                OutlineButton(stringResource(R.string.spend_cancel)) { removing = false }
                OutlineButton(stringResource(R.string.lockbox_remove_yes), enabled = !busy, color = Mts.Danger) { removing = false; actions.onRemove(item.name) }
            } else {
                val remove = stringResource(R.string.lockbox_remove_one, item.label)
                if (item.signIn) OutlineButton(stringResource(R.string.lockbox_google_again), enabled = !busy) { onAgain() }
                OutlineButton(stringResource(if (item.on) R.string.lockbox_switch_off else R.string.lockbox_switch_on), enabled = !busy) { actions.onSwitch(item.name, !item.on) }
                OutlineButton(stringResource(R.string.lockbox_remove), Modifier.semantics { contentDescription = remove }, enabled = !busy, color = Mts.Danger) { removing = true }
            }
        }
    }
}

/** The form. What is typed lives in this composition only, never in saved state, and the window stays out of screenshots while a value is in it. */
@Composable
private fun AddKey(box: LockboxState, busy: Boolean, onAdd: suspend (NewLockboxKey) -> Boolean, onCancel: () -> Unit) {
    val scope = rememberCoroutineScope()
    var label by remember { mutableStateOf("") }
    var sites by remember { mutableStateOf("") }
    var send by remember { mutableStateOf(LockboxSend.Bearer) }
    var header by remember { mutableStateOf("") }
    var values by remember { mutableStateOf<Map<String, String>>(emptyMap()) }
    var shown by remember { mutableStateOf<Set<String>>(emptySet()) }
    SecretEntryGuard(values.values.any { it.isNotEmpty() })
    val key = LockboxFacts.newKey(label, sites, send, header, values, box)
    val words = mapOf("key" to R.string.lockbox_key, "username" to R.string.lockbox_username, "password" to R.string.lockbox_password)
    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp).testTag("lockbox-form"), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        PlainField(stringResource(R.string.lockbox_label), label, stringResource(R.string.lockbox_label_example), !busy, fieldModifier = Modifier.testTag("lockbox-label")) { label = it }
        val name = LockboxFacts.nameFrom(label, send)
        if (box.items.any { it.name == name }) Text(stringResource(R.string.lockbox_replaces, name), style = HqType.BodySm, color = Mts.Amber)
        PlainField(stringResource(R.string.lockbox_sites), sites, SITE_EXAMPLE, !busy, fieldModifier = Modifier.testTag("lockbox-sites")) { sites = it }
        Text(stringResource(if (send == LockboxSend.Typed) R.string.lockbox_site_page_hint else R.string.lockbox_sites_hint), style = Small, color = Mts.InkMuted)
        Text(stringResource(R.string.lockbox_send), style = HqType.BodySmBold, color = Mts.Ink)
        LockboxSend.entries.forEach { s ->
            Row(
                Modifier.fillMaxWidth().heightIn(min = 48.dp).selectable(selected = s == send, enabled = !busy, role = Role.RadioButton) { send = s; values = emptyMap(); shown = emptySet() },
                horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(stringResource(s.label), style = HqType.BodySm, color = Mts.Ink, modifier = Modifier.weight(1f))
                if (s == send) Icon(HqIcons.Check, null, Modifier.size(18.dp), tint = Mts.BrandGreen)
            }
        }
        if (send == LockboxSend.Header) PlainField(stringResource(R.string.lockbox_header), header, HEADER_EXAMPLE, !busy) { header = it }
        for (f in send.fields) {
            val said = stringResource(words.getValue(f))
            SecretField(
                label = said, value = values[f].orEmpty(), hint = "", show = f in shown, enabled = !busy, fieldModifier = Modifier.testTag("lockbox-$f"),
                showLabel = stringResource(R.string.secret_request_show, said), hideLabel = stringResource(R.string.secret_request_hide, said),
                onShow = { shown = if (f in shown) shown - f else shown + f }, onChange = { values = values + (f to it) },
            )
        }
        Text(stringResource(R.string.lockbox_keeps), style = Small, color = Mts.InkMuted)
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlineButton(stringResource(R.string.spend_cancel), enabled = !busy) { values = emptyMap(); onCancel() }
            PrimaryButton(stringResource(if (key?.replace == true) R.string.lockbox_replace else R.string.lockbox_save), Modifier.testTag("lockbox-save"), enabled = key != null && !busy, busy = busy) {
                if (key != null) scope.launch { if (onAdd(key)) values = emptyMap() }
            }
        }
    }
}

/** The row on What HQ may do that opens the Lockbox. */
@Composable
internal fun LockboxRow(onOpen: () -> Unit) {
    Column(Modifier.padding(top = 12.dp)) {
        Group {
            Row(
                Modifier.fillMaxWidth().heightIn(min = 64.dp).clickable(role = Role.Button, onClick = onOpen).padding(horizontal = 16.dp, vertical = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(Modifier.weight(1f)) {
                    Text(stringResource(R.string.row_lockbox), style = HqType.BodyBold, color = Mts.Ink)
                    Text(stringResource(R.string.sethint_lockbox), style = Small, color = Mts.InkMuted)
                }
                Icon(HqIcons.ChevronRight, null, Modifier.size(18.dp), tint = Mts.InkMuted)
            }
        }
    }
}

@Composable
private fun Words(text: String, warn: Boolean = false) =
    Text(text, style = HqType.BodySm, color = if (warn) Mts.Amber else Mts.InkMuted, modifier = Modifier.padding(start = 20.dp, top = 8.dp, end = 20.dp))

@Composable
private fun Under(content: @Composable () -> Unit) = Row(Modifier.padding(start = 16.dp, top = 12.dp, end = 16.dp)) { content() }

@Composable
private fun Line(title: String, line: String, end: @Composable () -> Unit) {
    Row(Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(horizontal = 16.dp, vertical = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Text(title, style = HqType.BodyBold, color = Mts.Ink)
            Text(line, style = Small, color = Mts.InkMuted)
        }
        end()
    }
}
