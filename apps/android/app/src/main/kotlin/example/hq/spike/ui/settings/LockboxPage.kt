package example.hq.spike.ui.settings

import android.content.Context
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import example.hq.spike.R
import example.hq.spike.data.BrowserChoice
import example.hq.spike.data.GooglePlace
import example.hq.spike.data.GoogleSignIn
import example.hq.spike.data.HqClient
import example.hq.spike.data.HqServices
import example.hq.spike.data.HqUnavailable
import example.hq.spike.data.KnownTool
import example.hq.spike.data.LockboxAccess
import example.hq.spike.data.LockboxCaller
import example.hq.spike.data.LockboxPermission
import example.hq.spike.data.LockboxState
import example.hq.spike.data.LockboxWho
import example.hq.spike.data.NewLockboxKey
import example.hq.spike.data.ToolSignIn
import example.hq.spike.data.answerNotification
import example.hq.spike.data.connectGoogle
import example.hq.spike.data.connectTool
import example.hq.spike.data.finishGoogle
import example.hq.spike.data.googleFound
import example.hq.spike.data.finishTool
import example.hq.spike.data.importLogins
import example.hq.spike.data.lockbox
import example.hq.spike.data.loginRun
import example.hq.spike.data.putLockboxKey
import example.hq.spike.data.removeLockboxKey
import example.hq.spike.data.setLockboxLevel
import example.hq.spike.data.shutLockbox
import example.hq.spike.data.signInWithLogin
import example.hq.spike.data.switchLockboxKey
import example.hq.spike.data.takeBackLockbox
import example.hq.spike.ui.helpers.OutlineButton
import example.hq.spike.ui.inbox.PrimaryButton
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.shell.rememberWords
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.io.InputStream
import java.time.Instant
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private val Small = HqType.Caption.copy(fontSize = 13.sp, lineHeight = 18.sp)

private const val LOGINS_FILE_MAX = 2 * 1024 * 1024

/** How often to look whether a sign-in at a tool, or one in the owner's Chrome, has moved on. */
private const val LOOK_AGAIN_MS = 3_000L
private const val LOGIN_LOOK_MS = 1_000L

/** What the owner can do in the Lockbox. A suspending one answers whether HQ took it. */
internal class LockboxActions(
    val onAdd: suspend (NewLockboxKey) -> Boolean,
    val onRemove: (String) -> Unit,
    val onSwitch: (String, Boolean) -> Unit,
    val onShut: (Boolean) -> Unit,
    /** One caller's level for one item, or for every tool when none is named; then back to the sheet it came from. */
    /** The last one is how many seconds the level lasts, null for until changed. */
    val onLevel: (LockboxCaller, LockboxAccess, String?, LockboxSheet, Long?) -> Unit,
    val onTakeBack: (LockboxPermission) -> Unit,
    val onRetry: () -> Unit,
    /** Begins a sign-in and opens Google; whether it got that far. */
    val onGoogle: suspend (GoogleSignIn) -> Boolean = { false },
    val onFinishGoogle: suspend (String) -> Boolean = { false },
    /** Where the owner has a Google client already; none when HQ cannot say. */
    val googleFound: suspend () -> List<GooglePlace> = { emptyList() },
    /** The same for another tool, which may want no sign-in at all. */
    val onTool: suspend (ToolSignIn) -> ToolStep = { ToolStep.Failed },
    val onFinishTool: suspend (String) -> Boolean = { false },
    /** The page the owner was sent to, once more. */
    val onOpenAgain: () -> Unit = {},
    /** Lets the owner pick the file a password manager exported. */
    val onImport: () -> Unit = {},
    /** Types a login into its site in the owner's Chrome, once they allow it. */
    val onSignIn: (String, BrowserChoice?) -> Unit = { _, _ -> },
    val onAnswerSignIn: (String, Boolean) -> Unit = { _, _ -> },
    val onCloseSignIn: () -> Unit = {},
)

internal enum class LockboxTab(val label: Int) { Tools(R.string.lockbox_tab_tools), Logins(R.string.lockbox_tab_logins), Agents(R.string.lockbox_tab_agents) }

/** The one sheet that is open. A level sheet remembers what it was opened from. */
internal sealed interface LockboxSheet {
    /** [fresh]: its sign-in was finished a moment ago. */
    data class Item(val name: String, val fresh: Boolean = false) : LockboxSheet
    data class Agent(val who: LockboxWho) : LockboxSheet
    data class Level(val name: String, val who: LockboxWho, val from: LockboxSheet) : LockboxSheet
    data class Key(val login: Boolean) : LockboxSheet

    /** A Google sign-in: the name of one to renew, empty for a new one. */
    data class Google(val again: String = "") : LockboxSheet

    /** The same for another tool, or one HQ knows the address of. */
    data class Tool(val again: String = "", val known: KnownTool? = null) : LockboxSheet
}

/** Settings, Lockbox: the tools HQ is connected to, the website logins, and how far each agent may go. The same as the web's. */
@Composable
internal fun LockboxPage() {
    val context = LocalContext.current
    val client = remember { HqServices.get(context).client }
    val scope = rememberCoroutineScope()
    val owner = LocalLifecycleOwner.current
    val failed = stringResource(R.string.memory_action_failed)
    var box by remember { mutableStateOf<LockboxState?>(null) }
    var unread by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var tab by remember { mutableStateOf(LockboxTab.Tools) }
    var sheet by remember { mutableStateOf<LockboxSheet?>(null) }
    // Set while the owner signs in at a tool, in the browser here or on another device: this page looks until it is there.
    var underWay by remember { mutableStateOf<LockboxLevels.UnderWay?>(null) }
    var page by remember { mutableStateOf("") }
    var signIn by remember { mutableStateOf<LoginShown?>(null) }
    // Counts the changes, so that an answer read before one is not shown after it.
    var changes by remember { mutableIntStateOf(0) }

    fun show(now: LockboxState) {
        box = now
        val done = underWay?.let { LockboxLevels.finished(it, now.items) } ?: return
        underWay = null
        sheet = LockboxSheet.Item(done, fresh = true)
    }
    suspend fun load() {
        unread = false
        val at = changes
        try {
            val now = client.lockbox()
            if (at == changes) show(now)
        } catch (e: HqUnavailable) {
            unread = box == null
        }
    }
    suspend fun change(run: suspend HqClient.() -> LockboxState): Boolean {
        if (busy) return false
        busy = true
        error = null
        changes++
        return try {
            show(client.run())
            true
        } catch (e: HqUnavailable) {
            error = e.serverMessage ?: failed
            false
        } finally {
            changes++
            busy = false
        }
    }
    /** Asks HQ for the page to sign in at and opens it. Null when HQ said no. */
    suspend fun begin(again: String, at: suspend HqClient.() -> String?): ToolStep {
        busy = true
        error = null
        return try {
            val url = client.at()
            if (url == null) {
                load()
                ToolStep.Open
            } else {
                underWay = LockboxLevels.UnderWay(box?.items.orEmpty(), again)
                page = url
                openWeb(context, url)
                ToolStep.SignIn
            }
        } catch (e: HqUnavailable) {
            error = e.serverMessage ?: failed
            ToolStep.Failed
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
    // The owner comes back from the tool's page in the browser: what it put in is read then.
    LifecycleResumeEffect(Unit) {
        scope.launch { if (box != null) load() }
        onPauseOrDispose {}
    }
    LaunchedEffect(underWay) {
        if (underWay != null) owner.lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
            while (true) { delay(LOOK_AGAIN_MS); load() }
        }
    }
    // HQ signs in by itself once the card is answered, here or in the inbox: this only watches.
    val watched = signIn?.takeIf { it.error == null }?.run?.takeIf { it.going }?.id
    LaunchedEffect(watched) {
        while (watched != null) {
            delay(LOGIN_LOOK_MS)
            signIn = try {
                val run = client.loginRun(watched)
                signIn?.let { if (it.run?.id == watched) it.copy(run = run) else it }
            } catch (e: HqUnavailable) {
                signIn?.copy(error = e.serverMessage ?: failed)
            }
        }
    }
    LockboxContent(
        box, unread, busy, error, tab, { tab = it }, sheet,
        onSheet = {
            error = null
            underWay = null
            sheet = it
        },
        signIn = signIn,
        actions = LockboxActions(
            onAdd = { key -> change { putLockboxKey(key) } },
            onRemove = { name -> scope.launch { if (change { removeLockboxKey(name) }) sheet = null } },
            onSwitch = { name, on -> scope.launch { change { switchLockboxKey(name, on) } } },
            onShut = { shut -> scope.launch { change { shutLockbox(shut) } } },
            onLevel = { caller, access, item, back, forSecs -> scope.launch { if (change { setLockboxLevel(caller.who, access, item, forSecs) }) sheet = back } },
            onTakeBack = { p -> scope.launch { change { takeBackLockbox(p) } } },
            onRetry = { scope.launch { load() } },
            onGoogle = { s -> begin(s.again) { connectGoogle(s) } == ToolStep.SignIn },
            onFinishGoogle = { address -> change { finishGoogle(address) } },
            googleFound = { try { client.googleFound() } catch (e: HqUnavailable) { emptyList() } },
            onTool = { s -> begin(s.again) { connectTool(s) } },
            onFinishTool = { address -> change { finishTool(address) } },
            onOpenAgain = { openWeb(context, page) },
            // File apps name a CSV in several ways.
            onImport = { pick.launch(arrayOf("text/*", "application/csv", "application/vnd.ms-excel", "application/octet-stream")) },
            onSignIn = { name, where ->
                signIn = LoginShown(name)
                scope.launch {
                    val next = try { LoginShown(name, client.signInWithLogin(name, where)) } catch (e: HqUnavailable) { LoginShown(name, error = e.serverMessage ?: failed) }
                    if (signIn?.name == name) signIn = next
                }
            },
            onAnswerSignIn = { card, yes ->
                scope.launch {
                    busy = true
                    try { client.answerNotification(card, if (yes) "approve" else "dismiss") } catch (e: HqUnavailable) { signIn = signIn?.copy(error = e.serverMessage ?: failed) } finally { busy = false }
                }
            },
            onCloseSignIn = { signIn = null },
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
internal fun LockboxContent(
    box: LockboxState?, unread: Boolean, busy: Boolean, error: String?, tab: LockboxTab, onTab: (LockboxTab) -> Unit, sheet: LockboxSheet?, onSheet: (LockboxSheet?) -> Unit,
    signIn: LoginShown?, actions: LockboxActions, now: Instant = Instant.now(),
) {
    if (box == null) {
        Page {
            Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                if (unread) {
                    Said(stringResource(R.string.lockbox_load_failed), Mts.Amber)
                    OutlineButton(stringResource(R.string.settings_try_again), onClick = actions.onRetry)
                } else Said(stringResource(R.string.settings_loading))
            }
        }
        return
    }
    val s = SheetScope(box, busy, error, now, actions, onSheet)
    Box(Modifier.fillMaxSize()) {
        Column(Modifier.fillMaxSize()) {
            Tabs(tab, onTab)
            key(tab) {
                Page {
                    Column(Modifier.padding(start = 16.dp, top = 12.dp, end = 16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                        if (error != null && sheet == null) Said(error, Mts.Amber)
                        if (box.shut) Shut(s) else if (box.trouble != null) Said(box.trouble, Mts.Amber)
                        when (tab) {
                            LockboxTab.Tools -> Tools(s)
                            LockboxTab.Logins -> LockboxLogins(s, signIn)
                            LockboxTab.Agents -> Agents(s)
                        }
                    }
                }
            }
        }
        if (sheet != null) key(sheet) { OpenSheet(s, sheet) }
    }
}

@Composable
private fun OpenSheet(s: SheetScope, sheet: LockboxSheet) {
    fun itemOf(name: String) = s.box.items.firstOrNull { it.name == name }
    fun callerOf(who: LockboxWho) = s.box.callers.firstOrNull { it.who == who }
    when (sheet) {
        is LockboxSheet.Item -> itemOf(sheet.name)?.let { if (it.login) LoginSheet(s, it) else ToolSheet(s, it, sheet.fresh) }
        is LockboxSheet.Agent -> callerOf(sheet.who)?.let { AgentSheet(s, it) }
        is LockboxSheet.Level -> {
            val item = itemOf(sheet.name)
            val caller = callerOf(sheet.who)
            if (item != null && caller != null) LevelSheet(s, item, caller, sheet.from)
        }
        is LockboxSheet.Key -> AddKeySheet(s, sheet.login)
        is LockboxSheet.Google -> ConnectGoogle(s, sheet.again)
        is LockboxSheet.Tool -> ConnectTool(s, itemOf(sheet.again), sheet.known)
    }
}

@Composable
private fun Tabs(tab: LockboxTab, onTab: (LockboxTab) -> Unit) {
    Column(Modifier.padding(horizontal = 16.dp)) {
        Row(Modifier.fillMaxWidth()) {
            LockboxTab.entries.forEach { t ->
                val on = t == tab
                Column(
                    Modifier.weight(1f).selectable(selected = on, role = Role.Tab) { if (!on) onTab(t) }.testTag("lockbox-tab-${t.name.lowercase()}"),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    Box(Modifier.heightIn(min = 45.dp), contentAlignment = Alignment.Center) { Text(stringResource(t.label), style = HqType.BodySmBold, color = if (on) Mts.Ink else Mts.InkMuted, maxLines = 1) }
                    Box(Modifier.padding(horizontal = 16.dp).fillMaxWidth().height(3.dp).clip(RoundedCornerShape(3.dp)).then(if (on) Modifier.background(Mts.BrandGreen) else Modifier))
                }
            }
        }
        Divider()
    }
}

@Composable
private fun Shut(s: SheetScope) {
    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(Mts.Surface100).padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(stringResource(R.string.lockbox_is_shut), style = HqType.BodyBold, color = Mts.Ink)
        Said(stringResource(R.string.lockbox_is_shut_body))
        PrimaryButton(stringResource(R.string.lockbox_open), enabled = !s.busy, busy = s.busy) { s.actions.onShut(false) }
    }
}

/** The tools HQ is connected to with who may use each, and one press for each it could be. */
@Composable
private fun Tools(s: SheetScope) {
    val tools = LockboxLevels.tools(s.box)
    val hq = stringResource(R.string.note_who_hq)
    Said(stringResource(R.string.lockbox_tools_intro))
    if (tools.isEmpty()) Said(stringResource(R.string.lockbox_tools_empty), Mts.Ink)
    else Lines(tools) { i ->
        val who = if (i.on) (listOf(hq) + LockboxLevels.users(s.box, i.name, s.now).map { it.name }).joinToString(", ") else stringResource(R.string.lockbox_off)
        LockboxLine(i.label, who, warn = !i.on, modifier = Modifier.testTag("item-${i.name}"), onPress = { s.onSheet(LockboxSheet.Item(i.name)) }, mark = { ToolMark(i.label, signOf(i)) }) { Onward() }
    }
    Head(stringResource(R.string.lockbox_pick))
    val google = stringResource(R.string.lockbox_pick_google)
    val picks = buildList {
        add(PickOne("google", if (tools.any { it.isGoogle }) stringResource(R.string.lockbox_pick_google_more) else google, google, null, LockboxSheet.Google()))
        LockboxLevels.toConnect(s.box).forEach { add(PickOne(it.label, it.label, it.label, null, LockboxSheet.Tool("", it))) }
        add(PickOne("other", stringResource(R.string.lockbox_tool_other), "", HqIcons.Plus, LockboxSheet.Tool()))
        add(PickOne("key", stringResource(R.string.lockbox_pick_key), "", HqIcons.Key, LockboxSheet.Key(login = false)))
    }
    picks.chunked(PICKS_ACROSS).forEach { row ->
        Row(Modifier.height(IntrinsicSize.Min), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            row.forEach { PickTile(it, !s.busy, Modifier.weight(1f)) { s.onSheet(it.opens) } }
            repeat(PICKS_ACROSS - row.size) { Box(Modifier.weight(1f)) }
        }
    }
}

private const val PICKS_ACROSS = 3

private class PickOne(val tag: String, val label: String, val mark: String, val sign: ImageVector?, val opens: LockboxSheet)

@Composable
private fun PickTile(pick: PickOne, enabled: Boolean, modifier: Modifier, onPress: () -> Unit) {
    Column(
        modifier.fillMaxHeight().heightIn(min = 104.dp).clip(RoundedCornerShape(12.dp)).background(Mts.Surface100).clickable(enabled = enabled, role = Role.Button, onClick = onPress).padding(horizontal = 6.dp, vertical = 12.dp).testTag("pick-${pick.tag.lowercase()}"),
        horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterVertically),
    ) {
        ToolMark(pick.mark, pick.sign)
        Text(pick.label, style = HqType.BodySmBold, color = Mts.Ink, textAlign = TextAlign.Center)
    }
}

/** Everybody who can work through HQ, and how many tools each may use. */
@Composable
private fun Agents(s: SheetScope) {
    val w = rememberWords()
    Said(stringResource(R.string.lockbox_agents_intro))
    Lines(listOf(null) + s.box.callers) { c ->
        if (c == null) LockboxLine(stringResource(R.string.note_who_hq), stringResource(R.string.lockbox_hq_all), mark = { HqMark() })
        else {
            val n = LockboxLevels.count(s.box, c, s.now)
            LockboxLine(c.name, if (n == 0) stringResource(R.string.lockbox_agent_none) else w.n(R.plurals.lockbox_agent_tools, n, n.toString()), onPress = { s.onSheet(LockboxSheet.Agent(c.who)) }, mark = { AgentMark(c) }) { Onward() }
        }
    }
    // What a card once gave a device, one kind of helper or an app that is gone. It holds until it is taken back.
    val others = LockboxLevels.others(s.box)
    if (others.isNotEmpty()) {
        Head(stringResource(R.string.lockbox_others))
        Lines(others) { p ->
            LockboxLine(LockboxFacts.usedAs(p.who), stringResource(LockboxFacts.may(p.access), s.box.labelOf(p.item))) {
                OutlineButton(stringResource(R.string.grants_revoke), enabled = !s.busy, color = Mts.DangerText) { s.actions.onTakeBack(p) }
            }
        }
    }
    if (!s.box.shut && s.box.items.isNotEmpty()) OutlineButton(stringResource(R.string.lockbox_shut_now), enabled = !s.busy, color = Mts.DangerText) { s.actions.onShut(true) }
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
