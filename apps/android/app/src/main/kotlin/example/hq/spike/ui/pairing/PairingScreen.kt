package example.hq.spike.ui.pairing

import android.app.Activity
import android.content.ContextWrapper
import android.content.pm.ApplicationInfo
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.os.PowerManager
import android.view.WindowManager
import android.provider.Settings
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentSize
import androidx.compose.runtime.collectAsState
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import example.hq.spike.R
import example.hq.spike.hotspot.PowerCutHotspot
import example.hq.spike.ui.shell.ConfirmCopy
import example.hq.spike.ui.shell.ConfirmDialog
import example.hq.spike.bridge.BridgePeer
import example.hq.spike.bridge.BridgeSupervisor
import example.hq.spike.bridge.BridgeState
import example.hq.spike.bridge.EdgeState
import example.hq.spike.bridge.SiteInfo
import example.hq.spike.bridge.FollowState
import example.hq.spike.bridge.JoinState
import example.hq.spike.ui.chat.blocks.IconAction
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.shell.LaunchedWhileStarted
import example.hq.spike.ui.shell.HideOverlays
import example.hq.spike.ui.shell.rememberLeaveTyped
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.asHeading
import example.hq.spike.ui.theme.codeSize
import example.hq.spike.ui.theme.Mts
import example.hq.spike.ui.theme.sideSafe
import kotlinx.coroutines.delay
import example.hq.spike.ui.theme.HqKeyboard

private const val PEERS_REFRESH_MS = 15_000L
private const val TICK_MS = 1_000L
private val QR_SIDE = 280.dp

/** The pairing screens: what this phone shows, what it scans and who is paired. */
@Composable
fun PairingHost(vm: PairingViewModel, onClose: () -> Unit) {
    val ui by vm.ui.collectAsStateWithLifecycle()
    val bridge by vm.bridge.collectAsStateWithLifecycle()
    BackHandler { if (ui.screen == PairingScreen.Home) onClose() else vm.home() }
    ProtectScreen(secret = ui.screen == PairingScreen.Show || ui.screen == PairingScreen.Joining || ui.screen == PairingScreen.Edge)
    Box(Modifier.fillMaxSize().background(Mts.Surface000).statusBarsPadding().navigationBarsPadding().sideSafe().imePadding()) {
        Column(Modifier.fillMaxSize()) {
            if (showsOuterTopBar(ui.screen, bridge.follow)) {
                TopBar(if (ui.screen == PairingScreen.Show && ui.computer) ComputerLine.SCREEN_TITLE else title(ui.screen)) { if (ui.screen == PairingScreen.Home) onClose() else vm.home() }
            }
            when (ui.screen) {
                PairingScreen.Home -> Home(vm, ui, bridge)
                PairingScreen.Show -> Show(vm, ui, bridge)
                PairingScreen.Scan -> Scan(vm, ui)
                PairingScreen.Paste -> Paste(vm, ui)
                PairingScreen.Confirm -> Confirm(vm, ui)
                PairingScreen.Joining -> Joining(vm, bridge, ui.repeatLink)
                PairingScreen.Edge -> Edge(vm, ui, bridge)
                PairingScreen.Finish -> Finish(vm, ui)
                PairingScreen.Approve -> example.hq.spike.ui.webhost.WebHostScreen(
                    page = example.hq.spike.ui.webhost.WebPage.Connect, onClose = vm::home, entry = ui.entry, onExternal = vm::connectionApproved,
                )
                PairingScreen.Return -> Return(ui)
                PairingScreen.Follow -> Follow(vm, bridge)
            }
        }
        ui.copyAsk?.let { peer -> KeepCopyDialog(onGo = { vm.letItKeepCopy(peer, true) }, onClose = { vm.askKeepCopy(null) }) }
        if (ui.takeOverAsk != null) TakeOverDialog(ui.takingOver, ui.planned, ui.moveStep, ui.takeOverError, ui.liveCopyAtMs, ui.hasModelKey, onGo = { words -> if (ui.planned) vm.moveHere(words) else vm.takeOver(words) }, onClose = { vm.askTakeOver(null) })
        ui.askRemove?.let { peer -> ConfirmDialog(ConfirmCopy.removeDevice(androidx.compose.ui.platform.LocalContext.current, peer.name.ifBlank { "Unnamed device" }), { vm.askRemove(null) }, vm::confirmRemove, error = ui.removeError) }
        pickPairingNotice(ui, bridge)?.let { notice ->
            Notice(notice.text, notice.isError, Modifier.align(Alignment.BottomCenter)) { vm.dismissLine(notice.source) }
        }
    }
}

/**
 * The code and the digits are one-time secrets: where Android allows it, keep them out of screenshots and the
 * recent-apps thumbnail. The app is built debuggable on purpose today (README), and `adb` screenshots are how it
 * is checked, so the flag applies to a build that is not. Touches through another app's window are ignored.
 */
@Composable
internal fun ProtectScreen(secret: Boolean) {
    val view = LocalView.current
    SideEffect { view.filterTouchesWhenObscured = true }
    HideOverlays()
    val context = LocalContext.current
    DisposableEffect(secret) {
        val window = generateSequence(context) { (it as? ContextWrapper)?.baseContext }.filterIsInstance<Activity>().firstOrNull()?.window
        val debuggable = context.applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE != 0
        val protect = secret && !debuggable
        if (protect) window?.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        onDispose { if (protect) window?.clearFlags(WindowManager.LayoutParams.FLAG_SECURE) }
    }
}

/** WebHostScreen draws its own back/title/reload bar, so PairingHost omits the outer TopBar for those screens. */
internal fun showsOuterTopBar(screen: PairingScreen, follow: FollowState): Boolean =
    screen != PairingScreen.Approve && !(screen == PairingScreen.Follow && follow is FollowState.Showing)

private fun title(s: PairingScreen) = when (s) {
    PairingScreen.Home -> PairingWords.TITLE
    PairingScreen.Show -> PairingWords.SHOW_TITLE
    PairingScreen.Scan -> PairingWords.SCAN_TITLE
    PairingScreen.Paste -> PairingWords.PASTE_TITLE
    PairingScreen.Confirm -> PairingWords.CONFIRM_TITLE
    PairingScreen.Joining -> "Pairing"
    PairingScreen.Edge -> PairingWords.EDGE_TITLE
    PairingScreen.Finish -> PairingWords.FINISH_TITLE
    PairingScreen.Approve -> PairingWords.FINISH_TITLE
    PairingScreen.Return -> PairingWords.RETURN_TITLE
    PairingScreen.Follow -> PairingWords.FOLLOW_TITLE
}

@Composable
internal fun TopBar(title: String, onBack: () -> Unit) {
    Row(Modifier.fillMaxWidth().heightIn(min = 64.dp).padding(start = 4.dp, end = 16.dp), verticalAlignment = Alignment.CenterVertically) {
        IconAction(HqIcons.ArrowBack, "Back", iconSize = 24.dp, onClick = onBack)
        Text(title, style = HqType.ScreenTitle, color = Mts.Ink, modifier = Modifier.asHeading().padding(start = 4.dp))
    }
}

@Composable
internal fun Page(content: @Composable () -> Unit) {
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(start = 16.dp, end = 16.dp, bottom = 24.dp)) { content() }
}

@Composable
internal fun Body(text: String, modifier: Modifier = Modifier) = Text(text, style = HqType.Body, color = Mts.InkMuted, modifier = modifier)

@Composable
internal fun Label(text: String) = Text(text.uppercase(), style = HqType.Group.copy(letterSpacing = 0.06.em), color = Mts.InkMuted, modifier = Modifier.padding(top = 24.dp, bottom = 8.dp))

@Composable
internal fun PillButton(text: String, primary: Boolean = true, enabled: Boolean = true, tag: String = text, onClick: () -> Unit) {
    val background = if (primary) Mts.BrandGreen else Mts.Surface200
    val ink = if (primary) Mts.OnGreen else Mts.Ink
    Box(
        Modifier.testTag(tag).fillMaxWidth().heightIn(min = 52.dp).clip(RoundedCornerShape(26.dp))
            .background(if (enabled) background else Mts.Surface200)
            .clickable(enabled = enabled, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) { Text(text, style = HqType.BodyBold, color = if (enabled) ink else Mts.Line) }
}

@Composable
internal fun Notice(text: String, isError: Boolean, modifier: Modifier, onDismiss: () -> Unit) {
    if (!isError) {
        LaunchedEffect(text) { delay(example.hq.spike.ui.shell.AttentionBudget.PLAIN_SNACKBAR_MS); onDismiss() }
    }
    example.hq.spike.ui.shell.SnackbarRow(text, if (isError) stringResource(R.string.close) else null, onDismiss, modifier)
}

// ---------------------------------------------------------------- home

@Composable
private fun Home(vm: PairingViewModel, ui: PairingUi, bridge: BridgeState) {
    LaunchedWhileStarted(bridge.running) {
        while (bridge.running) { vm.refresh(); delay(PEERS_REFRESH_MS) }
    }
    Page {
        Body(PairingWords.INTRO)
        Row(Modifier.fillMaxWidth().padding(top = 20.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(stringResource(R.string.pairing_paired_devices), style = HqType.BodyBold, color = Mts.Ink)
                Text(PairingWords.switchLine(bridge), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.testTag("switch-line"))
            }
            Switch(
                checked = bridge.enabled, onCheckedChange = vm::setPairedDevices, modifier = Modifier.testTag("paired-switch"),
                colors = SwitchDefaults.colors(checkedTrackColor = Mts.BrandGreen, checkedThumbColor = Mts.OnGreen),
            )
        }
        PairingWords.relayLine(bridge.relay)?.let { Text(it, style = HqType.Caption, color = Mts.InkMuted, modifier = Modifier.padding(top = 4.dp)) }
        RelayRow()
        BatteryNotice(bridge)
        Spacer(Modifier.height(20.dp))
        PillButton(PairingWords.ADD_PHONE, tag = "add-phone") { vm.addPhone() }
        Spacer(Modifier.height(12.dp))
        PillButton(ComputerLine.BUTTON, primary = false, tag = "add-computer") { vm.addComputer() }
        Spacer(Modifier.height(12.dp))
        PillButton("Show a code", primary = false, tag = "show-code") { vm.showCode() }
        Spacer(Modifier.height(12.dp))
        PillButton("Scan a code", primary = false, tag = "scan-code") { vm.go(PairingScreen.Scan) }
        Spacer(Modifier.height(12.dp))
        PillButton("Paste a link", primary = false, tag = "paste-link") { vm.go(PairingScreen.Paste) }
        Label(PairingWords.EDGE_TITLE)
        Body(PairingWords.edgeLine(bridge.edgeInfo), Modifier.testTag("edge-line"))
        Spacer(Modifier.height(12.dp))
        PillButton(if (bridge.edgeInfo == null) PairingWords.EDGE_REGISTER else PairingWords.EDGE_REPLACE, primary = false, tag = "edge-register") { vm.go(PairingScreen.Edge) }
        if (bridge.edgeInfo != null) {
            Spacer(Modifier.height(12.dp))
            ForgetEdge(vm::forgetEdge)
            AlsoEdges(bridge.edgeAlso, vm::addEdge)
            ConnectorRow(vm, bridge)
            SiteRow(bridge.site, onServe = vm::serveSite, onStop = vm::stopSite)
        }
        Label("Paired with this phone")
        val peers = bridge.peers
        when {
            peers == null -> Body(if (bridge.enabled) "Looking…" else "Turn paired devices on to see them.")
            peers.isEmpty() && example.hq.spike.ui.firstrun.FirstRunStore(LocalContext.current).movedSeen() -> {
                Text(stringResource(R.string.moved_none_paired_title), style = HqType.BodyBold, color = Mts.Ink)
                Body(stringResource(R.string.moved_none_paired_body))
            }
            peers.isEmpty() -> Body("No device is paired.")
            else -> peers.forEach { PeerRow(it, bridge, vm) { vm.askRemove(it) } }
        }
    }
}

/** Taking the phone off the edge ends its public name, and only a new link brings one back, so it asks first. */
@Composable
internal fun ForgetEdge(onForget: () -> Unit) {
    var asking by remember { mutableStateOf(false) }
    PillButton(PairingWords.EDGE_FORGET, primary = false, tag = "edge-forget") { asking = true }
    if (!asking) return
    androidx.compose.material3.AlertDialog(
        onDismissRequest = { asking = false },
        title = { Text(PairingWords.EDGE_FORGET_TITLE, style = HqType.BodyBold, color = Mts.Ink) },
        text = { Text(PairingWords.EDGE_FORGET_BODY, style = HqType.BodySm, color = Mts.InkMuted) },
        confirmButton = { TextButton(onClick = { asking = false; onForget() }, modifier = Modifier.testTag("edge-forget-yes")) { Text(PairingWords.EDGE_FORGET, style = HqType.BodyBold, color = Mts.DangerText) } },
        dismissButton = { TextButton(onClick = { asking = false }) { Text(PairingWords.EDGE_FORGET_KEEP, style = HqType.BodyBold, color = Mts.InkMuted) } },
        containerColor = Mts.Surface100,
    )
}

/** The relay choice: n0's public relays by default, direct only, or the owner's own relay. */
@Composable
private fun RelayRow() {
    val context = LocalContext.current
    var current by remember { mutableStateOf(BridgeSupervisor.relay(context)) }
    var editing by remember { mutableStateOf(false) }
    Row(Modifier.fillMaxWidth().padding(top = 12.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Text(PairingWords.RELAY_TITLE, style = HqType.BodyBold, color = Mts.Ink)
            Text(PairingWords.relayValue(current), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.testTag("relay-value"))
        }
        TextButton(onClick = { editing = true }, modifier = Modifier.testTag("relay-edit")) {
            Text(PairingWords.RELAY_CHANGE, color = Mts.Ink, style = HqType.BodySmBold)
        }
    }
    if (editing) {
        RelayDialog(current, onSave = { text -> BridgeSupervisor.setRelay(context, text).also { if (it) current = BridgeSupervisor.relay(context) } }, onClose = { editing = false })
    }
}

@Composable
private fun RelayDialog(current: String, onSave: (String?) -> Boolean, onClose: () -> Unit) {
    val before = if (current == "default") "" else current
    var text by remember { mutableStateOf(before) }
    var bad by remember { mutableStateOf(false) }
    val leave = rememberLeaveTyped(text != before, busy = false, onClose)
    androidx.compose.material3.AlertDialog(
        onDismissRequest = leave,
        title = { Text(PairingWords.RELAY_TITLE, style = HqType.BodyBold, color = Mts.Ink) },
        text = {
            Column {
                Text(PairingWords.RELAY_HELP, style = HqType.BodySm, color = Mts.InkMuted)
                androidx.compose.material3.OutlinedTextField(
                    value = text, onValueChange = { text = it.take(PairingWords.RELAY_MAX_CHARS); bad = false }, singleLine = true,
                    placeholder = { Text(PairingWords.RELAY_HINT) }, keyboardOptions = HqKeyboard.Address,
                    modifier = Modifier.fillMaxWidth().padding(top = 12.dp).testTag("relay-field"),
                )
                if (bad) Text(PairingWords.RELAY_BAD, style = HqType.BodySm, color = Mts.DangerText, modifier = Modifier.padding(top = 8.dp))
            }
        },
        confirmButton = { TextButton(onClick = { if (onSave(text.trim().ifEmpty { null })) onClose() else bad = true }) { Text(PairingWords.RELAY_SAVE, style = HqType.BodyBold, color = Mts.BrandBlue) } },
        dismissButton = { TextButton(onClick = leave) { Text(PairingWords.RELAY_CANCEL, style = HqType.BodyBold, color = Mts.InkMuted) } },
        containerColor = Mts.Surface100,
    )
}

/** The further edges, and the way to add one so that one edge stopping does not take the phone's names down. */
@Composable
internal fun AlsoEdges(hostnames: List<String>, onAdd: () -> Unit) {
    hostnames.forEach { Body(PairingWords.edgeAlsoLine(it), Modifier.testTag("edge-also")) }
    if (hostnames.size < PairingWords.MAX_FURTHER_EDGES) {
        Spacer(Modifier.height(12.dp))
        PillButton(PairingWords.EDGE_ADD, primary = false, tag = "edge-add", onClick = onAdd)
    }
}

/** Serving a website behind the registered edge, after the owner has read that anyone can then open it. */
@Composable
internal fun SiteRow(site: SiteInfo?, onServe: (String, Int) -> Unit, onStop: () -> Unit) {
    var asking by remember { mutableStateOf(false) }
    Spacer(Modifier.height(12.dp))
    if (site == null) {
        PillButton(PairingWords.SITE_ON, primary = false, tag = "site-on") { asking = true }
    } else {
        Body(PairingWords.siteLine(site), Modifier.testTag("site-line"))
        Spacer(Modifier.height(12.dp))
        PillButton(PairingWords.SITE_STOP, primary = false, tag = "site-stop", onClick = onStop)
    }
    if (asking) SiteDialog(onServe = { name, port -> asking = false; onServe(name, port) }, onClose = { asking = false })
}

@Composable
private fun SiteDialog(onServe: (String, Int) -> Unit, onClose: () -> Unit) {
    var name by remember { mutableStateOf("") }
    var port by remember { mutableStateOf(PairingWords.SITE_DEFAULT_PORT) }
    val leave = rememberLeaveTyped(name.isNotBlank(), busy = false, onClose)
    androidx.compose.material3.AlertDialog(
        onDismissRequest = leave,
        title = { Text(PairingWords.SITE_TITLE, style = HqType.BodyBold, color = Mts.Ink) },
        text = {
            Column {
                Text(PairingWords.SITE_HELP, style = HqType.BodySm, color = Mts.InkMuted)
                androidx.compose.material3.OutlinedTextField(
                    value = name, onValueChange = { name = it.take(PairingWords.SITE_MAX_CHARS) }, singleLine = true,
                    placeholder = { Text(PairingWords.SITE_NAME_HINT) }, keyboardOptions = HqKeyboard.Address,
                    modifier = Modifier.fillMaxWidth().padding(top = 12.dp).testTag("site-name"),
                )
                androidx.compose.material3.OutlinedTextField(
                    value = port, onValueChange = { port = it.take(5) }, singleLine = true,
                    placeholder = { Text(PairingWords.SITE_PORT_HINT) }, keyboardOptions = HqKeyboard.Number,
                    modifier = Modifier.fillMaxWidth().padding(top = 8.dp).testTag("site-port"),
                )
                Text(PairingWords.SITE_TERMS, style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(top = 12.dp))
            }
        },
        confirmButton = {
            TextButton(
                enabled = PairingWords.siteReady(name, port),
                onClick = { PairingWords.sitePort(port)?.let { onServe(name.trim(), it) } },
                modifier = Modifier.testTag("site-yes"),
            ) { Text(PairingWords.SITE_YES, style = HqType.BodyBold, color = Mts.BrandBlue) }
        },
        dismissButton = { TextButton(onClick = leave) { Text(PairingWords.SITE_CANCEL, style = HqType.BodyBold, color = Mts.InkMuted) } },
        containerColor = Mts.Surface100,
    )
}

/** Turning the Claude connector on for the registered edge name, after the owner has read what it does. */
@Composable
private fun ConnectorRow(vm: PairingViewModel, bridge: BridgeState) {
    var asking by remember { mutableStateOf(false) }
    Spacer(Modifier.height(12.dp))
    val on = bridge.connector
    var now by remember { mutableStateOf(System.currentTimeMillis()) }
    // Every second only while there is a window to count down.
    LaunchedWhileStarted(on?.armedUntilMs) {
        while (true) {
            now = System.currentTimeMillis()
            delay(if (on?.armed(now) == true) TICK_MS else PEERS_REFRESH_MS)
        }
    }
    if (on == null) {
        PillButton(PairingWords.CONNECTOR_ON, primary = false, tag = "connector-on") { asking = true }
    } else {
        Body(PairingWords.CONNECTOR_ADD, Modifier.testTag("connector-next"))
        Text((on.publicUrl ?: "") + "/mcp", style = HqType.BodySm.copy(fontFamily = FontFamily.Monospace), color = Mts.Ink, modifier = Modifier.padding(vertical = 8.dp).testTag("connector-url"))
        if (on.armed(now)) {
            Body(PairingWords.connectorWindow(on.armedUntilMs ?: now), Modifier.testTag("connector-window"))
            Spacer(Modifier.height(12.dp))
            PillButton(PairingWords.CONNECTOR_CLOSE, primary = false, tag = "connector-close") { vm.disarmConnector() }
        } else {
            PillButton(PairingWords.CONNECTOR_ALLOW, tag = "connector-allow") { vm.armConnector() }
        }
        Spacer(Modifier.height(8.dp))
        PillButton(PairingWords.FINISH_OPEN, primary = false, tag = "connector-finish") { vm.go(PairingScreen.Finish) }
        Label(PairingWords.CONNECTOR_CONNECTED)
        if (on.grants.isEmpty()) Body(PairingWords.CONNECTOR_NONE_CONNECTED) else Body(PairingWords.CONNECTOR_CHANGE)
        if (on.grants.any { it.held }) Body(PairingWords.CONNECTOR_HELD, Modifier.testTag("connector-held"))
        on.grants.forEach { g ->
            Row(Modifier.fillMaxWidth().padding(vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(PairingWords.grantLine(g, now), style = HqType.BodySm, color = Mts.Ink, modifier = Modifier.weight(1f).testTag("grant-line"))
                if (g.held) TextButton(onClick = { vm.resumeGrant(g.id) }, modifier = Modifier.testTag("grant-resume")) { Text(PairingWords.CONNECTOR_RESUME, style = HqType.BodySmBold, color = Mts.BrandBlue) }
                TextButton(onClick = { vm.revokeGrant(g.id) }, modifier = Modifier.testTag("grant-disconnect")) { Text(PairingWords.CONNECTOR_DISCONNECT, style = HqType.BodySmBold, color = Mts.Ink) }
            }
        }
        Spacer(Modifier.height(12.dp))
        PillButton(PairingWords.CONNECTOR_OFF, primary = false, tag = "connector-off") { vm.disableConnector() }
    }
    if (asking) {
        androidx.compose.material3.AlertDialog(
            onDismissRequest = { asking = false },
            title = { Text(PairingWords.CONNECTOR_TITLE, style = HqType.BodyBold, color = Mts.Ink) },
            text = { Text(PairingWords.CONNECTOR_TERMS, style = HqType.BodySm, color = Mts.InkMuted) },
            confirmButton = { TextButton(onClick = { asking = false; vm.enableConnector() }, modifier = Modifier.testTag("connector-yes")) { Text(PairingWords.CONNECTOR_YES, style = HqType.BodyBold, color = Mts.BrandBlue) } },
            dismissButton = { TextButton(onClick = { asking = false }) { Text(PairingWords.CONNECTOR_NO, style = HqType.BodyBold, color = Mts.InkMuted) } },
            containerColor = Mts.Surface100,
        )
    }
}

/** Android may pause a sleeping app; the owner can allow this one to run freely (the same page as Settings, Keep running). */
@Composable
private fun BatteryNotice(bridge: BridgeState) {
    val context = LocalContext.current
    var ignoring by remember { mutableStateOf(true) }
    LifecycleResumeEffect(Unit) {
        ignoring = context.getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(context.packageName)
        onPauseOrDispose {}
    }
    if (!PairingWords.showBatteryNotice(bridge, ignoring)) return
    Column(Modifier.fillMaxWidth().padding(top = 16.dp)) {
        Text(PairingWords.BATTERY_NOTICE, style = HqType.BodySm, color = Mts.Amber, modifier = Modifier.testTag("battery-notice"))
        TextButton(onClick = { context.startActivity(Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS)) }) {
            Text(PairingWords.BATTERY_BUTTON, color = Mts.Ink, style = HqType.BodySmBold)
        }
    }
}

@Composable
private fun PeerRow(peer: BridgePeer, bridge: BridgeState, vm: PairingViewModel, onRemove: () -> Unit) {
    val now = System.currentTimeMillis() / MS_PER_SEC
    val tag = peer.id.take(8)
    val shown = (bridge.follow as? FollowState.Showing)?.id == peer.id || (bridge.follow as? FollowState.Asking)?.id == peer.id
    val allowed = peer.id.lowercase() in bridge.followers
    val seen = peer.id.lowercase() in bridge.factsPeers
    val seesApps = peer.id.lowercase() in bridge.appsPeers
    val switches = peer.id.lowercase() in bridge.hotspotPeers
    Column(Modifier.fillMaxWidth().testTag("peer-$tag")) {
        Row(Modifier.fillMaxWidth().heightIn(min = 64.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f).padding(vertical = 8.dp)) {
                Text(peer.name.ifBlank { "Unnamed device" }, style = HqType.BodyBold, color = Mts.Ink)
                Text(PairingWords.peerLine(peer, now), style = HqType.BodySm, color = Mts.InkMuted)
            }
            TextButton(onClick = onRemove) { Text(stringResource(R.string.outbox_remove), color = Mts.Ink, style = HqType.BodySmBold) }
        }
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            if (shown) {
                TextButton(onClick = vm::openItsHq, modifier = Modifier.testTag("follow-open-$tag")) { Text(PairingWords.FOLLOW_OPEN, color = Mts.Ink, style = HqType.BodySmBold) }
                TextButton(onClick = vm::showOwnHq, modifier = Modifier.testTag("follow-stop-$tag")) { Text(PairingWords.FOLLOW_STOP, color = Mts.Ink, style = HqType.BodySmBold) }
            } else {
                TextButton(onClick = { vm.showItsHq(peer) }, modifier = Modifier.testTag("follow-start-$tag")) { Text(PairingWords.FOLLOW_START, color = Mts.Ink, style = HqType.BodySmBold) }
            }
            TextButton(onClick = { vm.letItShow(peer, !allowed) }, modifier = Modifier.testTag("follow-allow-$tag")) {
                Text(if (allowed) PairingWords.FOLLOW_ALLOWED_STOP else PairingWords.FOLLOW_ALLOW, color = Mts.Ink, style = HqType.BodySmBold)
            }
        }
        if (allowed) Body(PairingWords.FOLLOW_ALLOWED_LINE, Modifier.testTag("follow-allowed-line-$tag"))
        TextButton(onClick = { if (peer.keepsCopy) vm.letItKeepCopy(peer, false) else vm.askKeepCopy(peer) }, modifier = Modifier.testTag("copy-allow-$tag")) {
            Text(if (peer.keepsCopy) PairingWords.COPY_ALLOWED_STOP else PairingWords.COPY_ALLOW, color = Mts.Ink, style = HqType.BodySmBold)
        }
        if (peer.keepsCopy) Body(PairingWords.COPY_ALLOWED_LINE, Modifier.testTag("copy-allowed-line-$tag"))
        TextButton(onClick = { vm.letItSee(peer, !seen) }, modifier = Modifier.testTag("facts-allow-$tag")) {
            Text(if (seen) PairingWords.FACTS_ALLOWED_STOP else PairingWords.FACTS_ALLOW, color = Mts.Ink, style = HqType.BodySmBold)
        }
        if (seen) Body(PairingWords.FACTS_ALLOWED_LINE, Modifier.testTag("facts-allowed-line-$tag"))
        TextButton(onClick = { vm.letItSeeApps(peer, !seesApps) }, modifier = Modifier.testTag("apps-allow-$tag")) {
            Text(if (seesApps) PairingWords.APPS_ALLOWED_STOP else PairingWords.APPS_ALLOW, color = Mts.Ink, style = HqType.BodySmBold)
        }
        if (seesApps) Body(PairingWords.APPS_ALLOWED_LINE, Modifier.testTag("apps-allowed-line-$tag"))
        if (PowerCutHotspot.supported()) {
            TextButton(onClick = { vm.letItSwitchHotspot(peer, !switches) }, modifier = Modifier.testTag("hotspot-allow-$tag")) {
                Text(if (switches) PairingWords.HOTSPOT_ALLOWED_STOP else PairingWords.HOTSPOT_ALLOW, color = Mts.Ink, style = HqType.BodySmBold)
            }
            if (switches) Body(PairingWords.HOTSPOT_ALLOWED_LINE, Modifier.testTag("hotspot-allowed-line-$tag"))
        }
        if (shown) {
            bridge.advice?.let { Body(it.text, Modifier.testTag("advice-$tag")) }
            val context = LocalContext.current
            var liveAtMs by remember { mutableStateOf<Long?>(null) }
            var lacksKey by remember { mutableStateOf(false) }
            LaunchedWhileStarted(bridge.warm) {
                while (true) {
                    liveAtMs = example.hq.spike.bridge.Takeover.liveCopyAt(context)
                    lacksKey = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { !example.hq.spike.KeyVault.hasModelKey(context) }
                    delay(LIVE_LOOK_MS)
                }
            }
            val live = liveAtMs
            if (live != null) Body(PairingWords.liveLine(live, System.currentTimeMillis()), Modifier.testTag("live-line-$tag"))
            // Said while there is time to add one, not only when the other phone has already stopped.
            if (lacksKey) Body(PairingWords.NO_AI_KEY, Modifier.testTag("no-key-line-$tag"))
            // "No copy is held yet" would be untrue beside a live one.
            if (live == null || bridge.warm?.name != null) Body(PairingWords.warmLine(bridge.warm, System.currentTimeMillis()), Modifier.testTag("warm-line-$tag"))
            TextButton(onClick = { vm.askTakeOver(peer, planned = true) }, modifier = Modifier.testTag("move-$tag")) { Text(PairingWords.MOVE_BUTTON, color = Mts.Ink, style = HqType.BodySmBold) }
            TextButton(onClick = { vm.askTakeOver(peer) }, modifier = Modifier.testTag("takeover-$tag")) { Text(PairingWords.TAKEOVER_BUTTON, color = Mts.Ink, style = HqType.BodySmBold) }
        }
    }
}

@Composable
private fun KeepCopyDialog(onGo: () -> Unit, onClose: () -> Unit) {
    androidx.compose.material3.AlertDialog(
        onDismissRequest = onClose,
        title = { Text(PairingWords.COPY_ASK_TITLE, style = HqType.BodyBold, color = Mts.Ink) },
        text = { Text(PairingWords.COPY_ASK_BODY, style = HqType.BodySm, color = Mts.InkMuted) },
        confirmButton = { TextButton(onClick = onGo, modifier = Modifier.testTag("copy-go")) { Text(PairingWords.COPY_ASK_GO, style = HqType.BodyBold, color = Mts.BrandBlue) } },
        dismissButton = { TextButton(onClick = onClose) { Text(PairingWords.RELAY_CANCEL, style = HqType.BodyBold, color = Mts.InkMuted) } },
        containerColor = Mts.Surface100,
    )
}

/**
 * Makes this phone the HQ from its held copy. With a live copy it only asks to go ahead; a backup needs the seven words, which
 * stay in this dialog and the restore, nowhere else.
 */
@Composable
private fun TakeOverDialog(working: Boolean, planned: Boolean, step: String?, error: String?, liveAtMs: Long?, hasModelKey: Boolean, onGo: (String) -> Unit, onClose: () -> Unit) {
    var words by remember { mutableStateOf("") }
    val leave = rememberLeaveTyped(words.isNotBlank(), working, onClose)
    androidx.compose.material3.AlertDialog(
        onDismissRequest = leave,
        title = { Text(if (planned) PairingWords.MOVE_TITLE else PairingWords.TAKEOVER_TITLE, style = HqType.BodyBold, color = Mts.Ink) },
        text = {
            Column {
                val warning = when {
                    planned -> PairingWords.MOVE_WARNING
                    liveAtMs != null -> PairingWords.liveTakeOverWarning(liveAtMs, System.currentTimeMillis())
                    else -> PairingWords.TAKEOVER_WARNING
                }
                Text(if (working) (step ?: PairingWords.TAKEOVER_WORKING) else warning, style = HqType.BodySm, color = Mts.InkMuted)
                if (!working) Text(PairingWords.moveGaps(hasModelKey), style = HqType.BodySm, color = Mts.InkMuted, modifier = Modifier.padding(top = 8.dp).testTag("takeover-gaps"))
                if (!working && liveAtMs == null) androidx.compose.material3.OutlinedTextField(
                    value = words, onValueChange = { words = it.take(TAKEOVER_MAX_CHARS) }, minLines = 2,
                    placeholder = { Text(PairingWords.TAKEOVER_HINT) }, keyboardOptions = HqKeyboard.Secret,
                    modifier = Modifier.fillMaxWidth().padding(top = 12.dp).testTag("takeover-words"),
                )
                if (!working && error != null) Text(error, style = HqType.BodySm, color = Mts.DangerText, modifier = Modifier.padding(top = 8.dp).testTag("takeover-error"))
            }
        },
        confirmButton = { if (!working) TextButton(onClick = { onGo(words) }, enabled = liveAtMs != null || words.isNotBlank()) { Text(if (planned) PairingWords.MOVE_BUTTON else PairingWords.TAKEOVER_GO, style = HqType.BodyBold, color = Mts.BrandBlue) } },
        dismissButton = { if (!working) TextButton(onClick = leave) { Text(PairingWords.RELAY_CANCEL, style = HqType.BodyBold, color = Mts.InkMuted) } },
        containerColor = Mts.Surface100,
    )
}

private const val TAKEOVER_MAX_CHARS = 300
private const val LIVE_LOOK_MS = 60_000L

/** Another paired phone's HQ shown on this phone: the page once it has answered, the reason and a way out until then. */
@Composable
private fun Follow(vm: PairingViewModel, bridge: BridgeState) {
    when (val f = bridge.follow) {
        is FollowState.Showing -> example.hq.spike.ui.webhost.WebHostScreen(page = example.hq.spike.ui.webhost.WebPage.Hub, onClose = vm::home)
        else -> Page {
            Body(PairingWords.followLine(f), Modifier.testTag("follow-line"))
            Spacer(Modifier.height(20.dp))
            PillButton(PairingWords.FOLLOW_STOP, primary = false, tag = "follow-stop") { vm.showOwnHq() }
        }
    }
}

private const val MS_PER_SEC = 1_000L

// ---------------------------------------------------------------- this phone shows a code

@Composable
private fun Show(vm: PairingViewModel, ui: PairingUi, bridge: BridgeState) {
    val context = LocalContext.current
    var now by remember { mutableStateOf(System.currentTimeMillis()) }
    LaunchedWhileStarted(bridge.ticket) { while (bridge.ticket != null) { now = System.currentTimeMillis(); delay(TICK_MS) } }
    Page {
        val ticket = bridge.ticket
        val request = bridge.request
        val end = bridge.ticketEnd
        when {
            request != null -> {
                Body(PairingWords.wants(request.name, request.joiner, ticket?.show == true), Modifier.testTag("wants"))
                DigitsField(ui.typed, vm::typeDigits)
                Spacer(Modifier.height(16.dp))
                PillButton("Pair", enabled = ui.typed.length == PairingWords.DIGITS_LENGTH, tag = "pair-digits") { vm.submitDigits() }
            }
            ticket != null && ui.computer -> {
                Computer(ticket.link, ticket.endsAt - now)
                Spacer(Modifier.height(12.dp))
                PillButton("Stop pairing", primary = false, tag = "cancel-code") { vm.home() }
            }
            ticket != null -> {
                Body(if (ticket.show) PairingWords.SHOW_HELP_PHONE else PairingWords.SHOW_HELP)
                Spacer(Modifier.height(16.dp))
                QrImage(ticket.link)
                Text(PairingWords.countdown(ticket.endsAt - now), style = HqType.BodyBold, color = Mts.Ink, modifier = Modifier.fillMaxWidth().padding(top = 12.dp).testTag("countdown"), textAlign = TextAlign.Center)
                Spacer(Modifier.height(12.dp))
                PillButton("Copy the link", primary = false, tag = "copy-link") { copy(context, ticket.link) }
                Spacer(Modifier.height(12.dp))
                PillButton("Stop pairing", primary = false, tag = "cancel-code") { vm.home() }
            }
            end != null -> {
                Body(PairingWords.ended(end, bridge.ticketShow), Modifier.testTag("ended"))
                Spacer(Modifier.height(16.dp))
                PillButton("Show a new code", tag = "show-new") { if (ui.computer) vm.addComputer() else vm.showCode() }
                Spacer(Modifier.height(12.dp))
                PillButton("Done", primary = false, tag = "done") { vm.home() }
            }
            else -> Body(if (bridge.running) "Making a code…" else "Starting…")
        }
    }
}

/** The line that adds a computer, to copy or send, with how long it works. */
@Composable
private fun Computer(link: String, leftMs: Long) {
    val context = LocalContext.current
    val version = remember { context.packageManager.getPackageInfo(context.packageName, 0).versionName }
    var windows by rememberSaveable { mutableStateOf(false) }
    val line = remember(link, version, windows) { ComputerLine.of(link, version, windows) } ?: return
    Body(if (windows) ComputerLine.HOW_WINDOWS else ComputerLine.HOW, Modifier.testTag("computer-how"))
    Text(
        line, style = HqType.BodySm.copy(fontFamily = FontFamily.Monospace), color = Mts.Ink,
        modifier = Modifier.fillMaxWidth().padding(top = 12.dp).clip(RoundedCornerShape(12.dp)).background(Mts.Surface100).padding(12.dp).testTag("computer-line"),
    )
    Spacer(Modifier.height(12.dp))
    PillButton(ComputerLine.COPY, tag = "computer-copy") { copy(context, line) }
    Spacer(Modifier.height(12.dp))
    PillButton(ComputerLine.SEND, primary = false, tag = "computer-send") {
        val send = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, line)
        context.startActivity(Intent.createChooser(send, null))
    }
    Text(ComputerLine.worksFor(PairingWords.countdown(leftMs)), style = HqType.BodyBold, color = Mts.Ink, modifier = Modifier.fillMaxWidth().padding(top = 12.dp).testTag("countdown"), textAlign = TextAlign.Center)
    Body(if (windows) ComputerLine.SYSTEMS_WINDOWS else ComputerLine.SYSTEMS, Modifier.padding(top = 12.dp))
    Spacer(Modifier.height(8.dp))
    PillButton(if (windows) ComputerLine.TO_UNIX else ComputerLine.TO_WINDOWS, primary = false, tag = "computer-system") { windows = !windows }
    Body(ComputerLine.REACH, Modifier.padding(top = 8.dp).testTag("computer-reach"))
}

@Composable
private fun QrImage(link: String) {
    val bitmap = remember(link) { QrCode.bitmap(link).asImageBitmap() }
    Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
        Image(
            bitmap, contentDescription = "Pairing code", filterQuality = FilterQuality.None,
            modifier = Modifier.size(QR_SIDE).background(Color.White).padding(8.dp).testTag("qr"),
        )
    }
}

private fun copy(context: Context, link: String) {
    val manager = context.getSystemService(ClipboardManager::class.java)
    // Keep the link out of the clipboard preview and history where the system allows.
    manager.setPrimaryClip(example.hq.spike.data.Clip.of("HQ pairing link", link, secret = true))
}

/** Six boxes' worth of digits in one field; the person types what the other device shows. */
@Composable
private fun DigitsField(value: String, onChange: (String) -> Unit) {
    BasicTextField(
        value = value, onValueChange = onChange, singleLine = true,
        keyboardOptions = HqKeyboard.Plain.copy(keyboardType = KeyboardType.NumberPassword),
        textStyle = HqType.H2.copy(color = Mts.Ink, letterSpacing = 0.4.em, textAlign = TextAlign.Center, fontFamily = FontFamily.Monospace, fontSize = 32.sp),
        cursorBrush = SolidColor(Mts.BrandGreen),
        modifier = Modifier.fillMaxWidth().padding(top = 16.dp).testTag("digits"),
        decorationBox = { inner ->
            Box(Modifier.fillMaxWidth().heightIn(min = 64.dp).clip(RoundedCornerShape(12.dp)).background(Mts.Surface100).border(1.dp, Mts.Hairline, RoundedCornerShape(12.dp)), contentAlignment = Alignment.Center) { inner() }
        },
    )
}

// ---------------------------------------------------------------- this phone scans a code

@Composable
private fun Scan(vm: PairingViewModel, ui: PairingUi) {
    val context = LocalContext.current
    val scan = rememberScanState()
    val cue = scan.cue
    Page {
        when (cue) {
            ScanCue.Asking -> Body("Asking for the camera…")
            ScanCue.Denied -> {
                Body(PairingWords.CAMERA_NEEDED)
                Spacer(Modifier.height(16.dp))
                PillButton(PairingWords.OPEN_SETTINGS, tag = "open-camera-settings") { openCameraSettings(context) }
            }
            ScanCue.CameraFailed -> {
                Body(PairingWords.CAMERA_FAILED)
                Spacer(Modifier.height(16.dp))
                PillButton(PairingWords.TRY_AGAIN, tag = "scan-try-again") { scan.tryAgain() }
            }
            ScanCue.Looking, ScanCue.NothingRead -> {
                Body(if (cue == ScanCue.NothingRead) PairingWords.SCAN_SLOW else PairingWords.SCAN_HELP)
                Spacer(Modifier.height(16.dp))
                androidx.compose.runtime.key(scan.attempt) {
                    QrScanner(Modifier.fillMaxWidth().height(360.dp).testTag("scanner"), onFailed = { scan.cameraFailed = true }) {
                        scan.reads += 1
                        vm.joinText(it)
                    }
                }
            }
        }
        // A code on a screen the camera cannot read (glare, a cracked lens, a link sent in a message) still pairs.
        Spacer(Modifier.height(16.dp))
        PillButton("Paste a link instead", primary = cue != ScanCue.Looking && cue != ScanCue.Asking, tag = "paste-instead") { vm.go(PairingScreen.Paste) }
    }
}

// ---------------------------------------------------------------- paste, confirm, joining

/** Where a link from another device is pasted: tall enough for the whole of it. */
@Composable
private fun LinkField(value: String, tag: String, hint: String = PairingWords.PASTE_HINT, onChange: (String) -> Unit) {
    BasicTextField(
        value = value, onValueChange = onChange, textStyle = HqType.BodySm.copy(color = Mts.Ink, fontFamily = FontFamily.Monospace),
        cursorBrush = SolidColor(Mts.BrandGreen), maxLines = 6,
        modifier = Modifier.fillMaxWidth().padding(top = 16.dp).testTag(tag),
        decorationBox = { inner ->
            Box(Modifier.fillMaxWidth().heightIn(min = 96.dp).clip(RoundedCornerShape(12.dp)).background(Mts.Surface100).padding(12.dp)) {
                if (value.isEmpty()) Text(hint, style = HqType.BodySm, color = Mts.InkMuted)
                inner()
            }
        },
        keyboardOptions = HqKeyboard.Address,
    )
}

@Composable
private fun Paste(vm: PairingViewModel, ui: PairingUi) {
    Page {
        Body("Paste the link from the other device.")
        LinkField(ui.link, "link-field", onChange = vm::editLink)
        Spacer(Modifier.height(16.dp))
        val context = LocalContext.current
        PillButton(PairingWords.PASTE_FROM_CLIPBOARD, primary = false, tag = "paste-clipboard") {
            val text = (context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager).primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(context)?.toString()?.trim()
            if (text.isNullOrEmpty()) vm.say(PairingWords.CLIPBOARD_EMPTY) else vm.editLink(text)
        }
        Spacer(Modifier.height(12.dp))
        PillButton("Pair", enabled = ui.link.isNotBlank(), tag = "pair-link") { vm.joinText(ui.link) }
    }
}

@Composable
private fun Finish(vm: PairingViewModel, ui: PairingUi) {
    Page {
        Body(PairingWords.FINISH_BODY)
        LinkField(ui.link, "finish-field", PairingWords.FINISH_HINT, vm::editLink)
        Spacer(Modifier.height(16.dp))
        PillButton(PairingWords.FINISH_GO, enabled = ui.link.isNotBlank(), tag = "finish-go") { vm.finishConnection(ui.link) }
    }
}

@Composable
private fun Return(ui: PairingUi) {
    val context = LocalContext.current
    val address = ui.callback.orEmpty()
    Page {
        Body(PairingWords.RETURN_BODY)
        Text(address, style = HqType.BodySm.copy(fontFamily = FontFamily.Monospace), color = Mts.Ink, maxLines = 6, modifier = Modifier.padding(vertical = 12.dp).testTag("return-url"))
        PillButton(PairingWords.RETURN_COPY, tag = "return-copy") {
            val clipboard = context.getSystemService(android.content.ClipboardManager::class.java)
            clipboard.setPrimaryClip(example.hq.spike.data.Clip.of("Claude connection", address, secret = true))
        }
        Spacer(Modifier.height(12.dp))
        PillButton(PairingWords.RETURN_SHARE, primary = false, tag = "return-share") {
            val send = android.content.Intent(android.content.Intent.ACTION_SEND).setType("text/plain").putExtra(android.content.Intent.EXTRA_TEXT, address)
            context.startActivity(android.content.Intent.createChooser(send, null))
        }
    }
}

@Composable
private fun Confirm(vm: PairingViewModel, ui: PairingUi) {
    Page {
        Body(PairingWords.CONFIRM_BODY)
        Spacer(Modifier.height(24.dp))
        PillButton("Pair", tag = "confirm-pair") { vm.startJoin(ui.link) }
        Spacer(Modifier.height(12.dp))
        PillButton("Cancel", primary = false, tag = "confirm-cancel") { vm.home() }
    }
}

@Composable
private fun Joining(vm: PairingViewModel, bridge: BridgeState, repeatLink: Boolean) {
    Page {
        when (val join = bridge.join) {
            JoinState.Idle, JoinState.Connecting -> Body(if (bridge.running) "Connecting to the other device…" else "Starting…")
            is JoinState.ShowDigits -> {
                Body(if (join.show) PairingWords.DIGITS_HELP_SHOW else PairingWords.DIGITS_HELP)
                Text(join.value, style = HqType.H2.copy(fontSize = codeSize(44), letterSpacing = 0.3.em, fontFamily = FontFamily.Monospace), color = Mts.Ink, textAlign = TextAlign.Center, modifier = Modifier.fillMaxWidth().padding(vertical = 32.dp).testTag("shown-digits"))
            }
            is JoinState.Done -> {
                // Added as a phone for the other one's HQ: the page opens as soon as that phone has let this one in.
                if (join.show) LaunchedEffect(bridge.follow) { if (bridge.follow is FollowState.Showing) vm.openItsHq() }
                Body(PairingWords.joined(join.name, join.id, join.show, bridge.follow), Modifier.testTag("joined"))
                Spacer(Modifier.height(16.dp))
                if (join.show && bridge.follow !is FollowState.Failed) PillButton(PairingWords.FOLLOW_STOP, primary = false, tag = "joined-own") { vm.showOwnHq() }
                else PillButton("Done", tag = "joined-done") { vm.home() }
            }
            is JoinState.Failed -> {
                Body(PairingWords.joinFailed(join.why, bridge.relay), Modifier.testTag("join-failed"))
                if (repeatLink) {
                    Spacer(Modifier.height(12.dp))
                    Body(PairingWords.LINK_REPEATED, Modifier.testTag("join-repeated"))
                }
                Spacer(Modifier.height(16.dp))
                PillButton("Back", tag = "join-back") { vm.home() }
            }
        }
    }
}

@Composable
private fun Edge(vm: PairingViewModel, ui: PairingUi, bridge: BridgeState) {
    // Idle with a registration on record is "done" only after this visit saw one go through.
    var registering by remember { mutableStateOf(false) }
    LaunchedEffect(bridge.edge) { if (bridge.edge.inFlight) registering = true }
    Page {
        when (val edge = bridge.edge) {
            EdgeState.Idle -> if (registering && bridge.edgeInfo != null) {
                Body(if (ui.addingEdge) PairingWords.EDGE_ADDED else PairingWords.edgeDone(bridge.edgeInfo), Modifier.testTag("edge-done"))
                Spacer(Modifier.height(16.dp))
                PillButton("Done", tag = "edge-done-button") { vm.home() }
            } else EdgeForm(vm, ui)
            EdgeState.Connecting -> Body(if (bridge.running) "Connecting to the edge…" else "Starting…")
            is EdgeState.ShowDigits -> {
                Body(PairingWords.EDGE_DIGITS_HELP)
                Text(edge.value, style = HqType.H2.copy(fontSize = codeSize(44), letterSpacing = 0.3.em, fontFamily = FontFamily.Monospace), color = Mts.Ink, textAlign = TextAlign.Center, modifier = Modifier.fillMaxWidth().padding(vertical = 32.dp).testTag("edge-shown-digits"))
            }
            is EdgeState.Failed -> {
                Body(edge.why, Modifier.testTag("edge-failed"))
                Spacer(Modifier.height(16.dp))
                PillButton("Back", tag = "edge-back") { vm.home() }
            }
        }
    }
}

@Composable
private fun EdgeForm(vm: PairingViewModel, ui: PairingUi) {
    Body(PairingWords.EDGE_INTRO)
    Spacer(Modifier.height(12.dp))
    Body(PairingWords.EDGE_PASTE_HELP)
    LinkField(ui.link, "edge-link-field", onChange = vm::editLink)
    Spacer(Modifier.height(16.dp))
    PillButton("Register", enabled = ui.link.isNotBlank(), tag = "edge-register-go") { vm.registerEdge(ui.link) }
}
