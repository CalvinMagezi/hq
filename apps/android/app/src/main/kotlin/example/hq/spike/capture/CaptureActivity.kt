package example.hq.spike.capture

import android.content.Intent
import android.os.Bundle
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import example.hq.spike.R
import example.hq.spike.ShellActivity
import example.hq.spike.LinkActivity
import example.hq.spike.bridge.BridgeSupervisor
import example.hq.spike.data.HqServices
import example.hq.spike.ui.shell.ConfirmDialog
import example.hq.spike.ui.shell.ConfirmKind
import example.hq.spike.ui.shell.ConfirmWords
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.shell.SheetBackHandler
import example.hq.spike.ui.shell.SheetScrim
import example.hq.spike.ui.shell.rememberSheetDrag
import example.hq.spike.ui.shell.sheetDrag
import example.hq.spike.ui.shell.Links
import example.hq.spike.ui.theme.HqTheme
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import java.time.LocalDate
import java.util.UUID
import kotlinx.coroutines.runBlocking
import example.hq.spike.data.folders
import example.hq.spike.ui.theme.HqKeyboard
import example.hq.spike.ui.shell.LeaveTypedDialog

/**
 * Save a thought, a link or a task from anywhere in Android in one step: a small sheet over the app the owner came from.
 * A save goes to app storage first, the sheet closes at once, and the send happens in the background.
 */
class CaptureActivity : ComponentActivity() {
    private val inbox = "Notebooks/Inbox"
    /** A save and open is waiting for HQ: the buttons are off so a second tap cannot queue another note. */
    private val sending = androidx.compose.runtime.mutableStateOf(false)
    /** A save held at the money guard: nothing is written until the owner chooses. */
    private val pendingSave = androidx.compose.runtime.mutableStateOf<PendingSave?>(null)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge(statusBarStyle = SystemBarStyle.dark(android.graphics.Color.TRANSPARENT), navigationBarStyle = SystemBarStyle.dark(android.graphics.Color.TRANSPARENT))
        // Another app can send any extra to this exported screen; one that cannot be read is treated as not sent.
        val subject = runCatching { intent.getStringExtra(Intent.EXTRA_SUBJECT) }.getOrNull()
        val text = runCatching { intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString() }.getOrNull()
        val shared = intent.action == Intent.ACTION_SEND
        val asked = runCatching { intent.getStringExtra(EXTRA_MODE) }.getOrNull()
        val start = if (shared && asked == null) CapturePrefs.startMode(null, CapturePrefs.shareOpens(this), CapturePrefs.lastMode(this)) else CapturePrefs.modeOf(asked) ?: CaptureMode.Note
        // While another device's HQ is on the screen, the folders offered are its own.
        val shown = BridgeSupervisor.followTarget(this).orEmpty()
        val client = if (shown.isEmpty()) HqServices.get(applicationContext).client else OutboxSender.clientFor(this, shown)
        setContent {
            HqTheme {
                val folders by produceFolders { client?.let { runCatching { it.folders() }.getOrNull() }.orEmpty() }
                val pending = pendingSave.value
                Box(Modifier.fillMaxSize()) {
                    CaptureSheet(start, subject, text, folders, sending.value, onClose = ::finish, onSave = { draft, open -> save(draft, open) })
                    pending?.let { held ->
                        ConfirmDialog(
                            ConfirmWords(
                                title = stringResource(R.string.capture_money_title),
                                body = stringResource(R.string.capture_money_body),
                                keep = stringResource(R.string.capture_money_cancel),
                                act = stringResource(R.string.capture_money_save),
                                busy = stringResource(R.string.capture_money_busy),
                                kind = ConfirmKind.Ask,
                            ),
                            onKeep = { pendingSave.value = null },
                            onAct = { pendingSave.value = null; save(held.draft, held.andOpen, confirmed = true) },
                        )
                    }
                }
            }
        }
    }

    /** The folders for "Save in", Inbox first and Notebooks only; empty while HQ does not answer. */
    @Composable
    private fun produceFolders(load: suspend () -> List<String>) = androidx.compose.runtime.produceState(listOf(inbox)) {
        val all = load().filter { it.startsWith("Notebooks/") }
        if (all.isNotEmpty()) value = (listOf(inbox) + all).distinct()
    }

    private fun save(draft: CaptureDraft, andOpen: Boolean, confirmed: Boolean = false) {
        if (!confirmed && CaptureWords.moneyMessage(draft.mode, draft.title, draft.body)) {
            pendingSave.value = PendingSave(draft, andOpen)
            return
        }
        CapturePrefs.rememberMode(this, draft.mode)
        if (draft.mode == CaptureMode.Chat) {
            handedDraft = CaptureWords.chatDraft(draft.title, draft.body)
            // While another device's HQ is shown, the words go to the chat box there, ready to send.
            val mirrored = BridgeSupervisor.followTarget(this) != null
            startActivity(Intent(this, ShellActivity::class.java).putExtra(Links.EXTRA, if (mirrored) "hq://chat?compose=1" else "hq://chat").putExtra(LinkActivity.OUTSIDE, mirrored).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP))
            finish()
            return
        }
        val id = "capture-" + UUID.randomUUID()
        val hq = BridgeSupervisor.followTarget(this).orEmpty()
        val q = if (draft.mode == CaptureMode.Note) {
            val enrich = if (intent.action == Intent.ACTION_SEND && CapturePrefs.smartLinks(this)) CaptureWords.link(draft.body) else null
            val body = CaptureWords.noteBody(draft.folder, draft.title, draft.body, enrich)
            Queued(id, Queued.KIND_NOTE, body.getString("title"), body, System.currentTimeMillis(), hq = hq)
        } else {
            Queued(id, Queued.KIND_TASK, draft.title.trim(), CaptureWords.taskBody(id, draft.title, draft.body, draft.priority, draft.due, CaptureWords.assignees(draft.assignTo)), System.currentTimeMillis(), hq = hq)
        }
        val box = Outbox.of(this)
        val app = applicationContext
        val waits = andOpen && q.isNote
        // Claimed before it is stored, so the poller's flush cannot send it a second time while this one waits for the path.
        if (waits) OutboxSender.hold(q.id)
        try { box.add(q) } catch (e: java.io.IOException) {
            Toast.makeText(app, app.getString(R.string.capture_storage_failed_toast), Toast.LENGTH_LONG).show()
            return
        }
        if (waits) {
            // The note's path only comes back from HQ, so opening it waits for the send; if HQ is down it opens later from the outbox.
            sending.value = true
            Thread {
                val result = runBlocking { OutboxSender.sendHeld(if (q.hq.isEmpty()) HqServices.get(app).client else OutboxSender.clientFor(app, q.hq), q) }
                // File writes stay off the main thread; a failed write leaves the item queued, and the poller finishes it.
                if (result is Sent.Done) try { OutboxSender.complete(box, SentLog.of(app), q, result.path) } catch (e: java.io.IOException) { /* sent again later, HQ drops the repeat */ }
                runOnUiThread {
                    when {
                        result is Sent.Done -> {
                            // A note in another device's HQ opens on that HQ's screen: the outside mark turns the app to it.
                            if (result.path != null) startActivity(Intent(this, ShellActivity::class.java).putExtra(Links.EXTRA, Links.noteLink(result.path)).putExtra(LinkActivity.OUTSIDE, q.hq.isNotEmpty()).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP))
                        }
                        result is Sent.Refused -> Toast.makeText(app, app.getString(R.string.capture_refused_toast, result.why), Toast.LENGTH_LONG).show()
                        else -> Toast.makeText(app, app.getString(R.string.capture_queued_toast), Toast.LENGTH_LONG).show()
                    }
                    finish()
                }
            }.start()
            return
        }
        Toast.makeText(app, app.getString(R.string.capture_saved_toast), Toast.LENGTH_SHORT).show()
        Thread { OutboxSender.flushNow(app) }.start()
        finish()
    }

    companion object {
        const val EXTRA_MODE = "mode"

        /**
         * The chat draft handed to the shell, kept in this process rather than in an extra: the shell is the launcher, so any app
         * can start it with extras, and a draft from one could sit in the message box unseen.
         */
        @Volatile private var handedDraft: String? = null

        /** The draft the capture sheet handed over, once; null when none did. */
        fun takeDraft(): String? = synchronized(this) { handedDraft.also { handedDraft = null } }
    }
}

private data class PendingSave(val draft: CaptureDraft, val andOpen: Boolean)

/** What is typed in the sheet. */
data class CaptureDraft(
    val mode: CaptureMode, val title: String, val body: String, val folder: String,
    val priority: String? = null, val due: String? = null, val assignTo: String = "",
)

private const val SCRIM_ALPHA = 0.62f
private val Priorities = listOf<Pair<String?, String>>(null to "None", "low" to "Low", "normal" to "Normal", "high" to "High", "urgent" to "Urgent")

@Composable
internal fun CaptureSheet(start: CaptureMode, subject: String?, text: String?, folders: List<String>, sending: Boolean, onClose: () -> Unit, onSave: (CaptureDraft, Boolean) -> Unit) {
    var mode by rememberSaveable { mutableStateOf(start) }
    var title by rememberSaveable { mutableStateOf(CaptureWords.titleFor(subject, text)) }
    // A link goes in the note's text; when the app shared only a link there is nothing else to write.
    var body by rememberSaveable { mutableStateOf(text.orEmpty()) }
    var folder by rememberSaveable { mutableStateOf("Notebooks/Inbox") }
    var pickFolder by remember { mutableStateOf(false) }
    var more by remember { mutableStateOf(false) }
    var priority by rememberSaveable { mutableStateOf<String?>(null) }
    var due by rememberSaveable { mutableStateOf<String?>(null) }
    var assignTo by rememberSaveable { mutableStateOf("") }
    LaunchedEffect(folders) { if (folder !in folders && folders.isNotEmpty()) folder = folders.first() }
    val preview = remember(subject, text) { CaptureWords.preview(subject, text) }
    val shape = RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp)
    // Opened empty from a widget, shortcut or tile: the owner came to type, so the keyboard is up on the field that matters.
    val typeFirst = subject == null && text == null
    val focus = remember { FocusRequester() }
    LaunchedEffect(mode) { if (typeFirst) runCatching { focus.requestFocus() } }
    // A tap outside only closes the sheet while nothing has been typed; typed words are never thrown away by a stray tap.
    val startTitle = rememberSaveable { title }
    val startBody = rememberSaveable { body }
    val dirty = title != startTitle || body != startBody
    val focusManager = LocalFocusManager.current
    val canSave = !sending && when (mode) { CaptureMode.Note -> title.isNotBlank() || body.isNotBlank(); CaptureMode.Task -> title.isNotBlank(); CaptureMode.Chat -> title.isNotBlank() || body.isNotBlank() }
    var leaving by rememberSaveable { mutableStateOf(false) }
    val drag = rememberSheetDrag(onClose)
    // Back and Close ask before they throw typed words away; with nothing typed they just close.
    SheetBackHandler(drag, enabled = !dirty)
    BackHandler(enabled = dirty) { leaving = true }
    Box(Modifier.fillMaxSize()) {
        // A tap outside closes the sheet only while nothing is typed; after that it just puts the keyboard away. A drag follows the same rule.
        SheetScrim(drag, strength = SCRIM_ALPHA, onTap = { if (dirty) focusManager.clearFocus() else drag.dismiss() })
        Column(
            Modifier.align(Alignment.BottomCenter).statusBarsPadding().padding(top = 8.dp).fillMaxWidth().sheetDrag(drag, enabled = !(dirty)).clip(shape).background(Mts.Surface100).clickable(interactionSource = remember { MutableInteractionSource() }, indication = null) {}
                .imePadding().navigationBarsPadding().padding(start = 16.dp, end = 16.dp, top = 12.dp, bottom = 16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Box(Modifier.align(Alignment.CenterHorizontally).width(32.dp).heightIn(min = 4.dp).clip(RoundedCornerShape(2.dp)).background(Mts.Line))
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(if (mode == CaptureMode.Task && subject == null && text == null) "New task" else "Capture", style = HqType.H2, color = Mts.Ink, modifier = Modifier.weight(1f))
                Box(Modifier.size(48.dp).clickable(role = Role.Button, onClickLabel = "Close", onClick = { if (dirty) leaving = true else onClose() }), contentAlignment = Alignment.Center) { Icon(HqIcons.Close, null, Modifier.size(24.dp), tint = Mts.Ink) }
            }
            ModeControl(mode) { mode = it }
            Column(Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                when (mode) {
                    CaptureMode.Note -> {
                        preview?.let { PreviewCard(it) }
                        Field("Title", title, { title = it }, singleLine = true)
                        Field("Note", body, { body = it }, minHeight = 72.dp, focus = focus)
                        FolderField(folder, pickFolder, folders, { pickFolder = !pickFolder }) { folder = it; pickFolder = false }
                    }
                    CaptureMode.Task -> {
                        Field("Title", title, { title = it }, singleLine = true, focus = focus)
                        Field("Notes (optional)", body, { body = it }, minHeight = 72.dp)
                        Static("Where", "Personal · Inbox")
                        Row(Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(role = Role.Button) { more = !more }, verticalAlignment = Alignment.CenterVertically) {
                            Text(stringResource(R.string.capture_more_options), style = HqType.BodySmBold, color = Mts.BrandBlue, modifier = Modifier.weight(1f))
                            Icon(if (more) HqIcons.ChevronUp else HqIcons.ChevronDown, null, Modifier.size(20.dp), tint = Mts.BrandBlue)
                        }
                        if (more) {
                            Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                Priorities.forEach { (key, label) -> Pill(label, priority == key) { priority = key } }
                            }
                            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                dueChoices().forEach { (value, label) -> Pill(label, due == value) { due = value } }
                            }
                            Field("Assign to", assignTo, { assignTo = it }, singleLine = true, hint = "Nobody. Naming a helper notifies it.", capitalization = KeyboardCapitalization.None)
                        }
                    }
                    CaptureMode.Chat -> {
                        preview?.let { PreviewCard(it) }
                        // One box for what goes to the chat: it shows the title and the text as they will be sent, and an edit moves both into the text.
                        Field("Add to the open chat", if (title.isEmpty()) body else CaptureWords.chatDraft(title, body), { title = ""; body = it }, minHeight = 96.dp, focus = focus)
                    }
                }
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Box(
                    Modifier.weight(1f).heightIn(min = 48.dp).clip(CircleShape).background(if (canSave) Mts.BrandGreen else Mts.Surface200).clickable(enabled = canSave, role = Role.Button) {
                        onSave(CaptureDraft(mode, title, body, folder, priority, due, assignTo), false)
                    },
                    contentAlignment = Alignment.Center,
                ) { Text(if (mode == CaptureMode.Chat) "Add to chat" else "Save", style = HqType.BodySmBold, color = if (canSave) Mts.OnGreen else Mts.InkMuted) }
                if (mode == CaptureMode.Note) Box(
                    Modifier.heightIn(min = 48.dp).clip(CircleShape).border(1.dp, Mts.Line, CircleShape).clickable(enabled = canSave, role = Role.Button) {
                        onSave(CaptureDraft(mode, title, body, folder), true)
                    }.padding(horizontal = 24.dp),
                    contentAlignment = Alignment.Center,
                ) { Text(stringResource(R.string.capture_save_and_open), style = HqType.BodySmBold, color = if (canSave) Mts.Ink else Mts.InkMuted) }
            }
        }
        if (leaving) LeaveTypedDialog(onKeep = { leaving = false }, onDiscard = onClose)
    }
}

private fun dueChoices(): List<Pair<String?, String>> {
    val today = LocalDate.now()
    return listOf(null to "None", today.toString() to "Today", today.plusDays(1).toString() to "Tomorrow", today.plusDays(7).toString() to "Next week")
}

@Composable
private fun ModeControl(mode: CaptureMode, onMode: (CaptureMode) -> Unit) {
    val shape = CircleShape
    Row(Modifier.fillMaxWidth().heightIn(min = 48.dp).clip(shape).border(1.dp, Mts.Line, shape)) {
        CaptureMode.entries.forEachIndexed { i, m ->
            val on = m == mode
            Row(
                Modifier.weight(1f).heightIn(min = 48.dp).then(if (on) Modifier.background(Mts.Surface200) else Modifier).semantics { selected = on }.clickable(role = Role.Tab) { onMode(m) },
                horizontalArrangement = Arrangement.spacedBy(6.dp, Alignment.CenterHorizontally), verticalAlignment = Alignment.CenterVertically,
            ) {
                if (on) Icon(HqIcons.Check, null, Modifier.size(18.dp), tint = Mts.Ink)
                Text(m.label, style = HqType.BodySmBold, color = if (on) Mts.Ink else Mts.InkMuted)
            }
        }
    }
}

@Composable
private fun PreviewCard(p: CaptureWords.Preview) {
    val shape = RoundedCornerShape(12.dp)
    Row(Modifier.fillMaxWidth().clip(shape).border(1.dp, Mts.Hairline, shape).padding(12.dp), horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
        Icon(HqIcons.Link, null, Modifier.size(20.dp), tint = Mts.BrandBlue)
        Column {
            Text(p.title, style = HqType.BodySmBold, color = Mts.Ink, maxLines = 1, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis)
            Text(p.where, style = HqType.Caption, color = Mts.InkMuted, maxLines = 1, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis)
        }
    }
}

@Composable
private fun Field(
    label: String, value: String, onChange: (String) -> Unit, singleLine: Boolean = false, minHeight: androidx.compose.ui.unit.Dp = 56.dp, hint: String? = null,
    focus: FocusRequester? = null, capitalization: KeyboardCapitalization = KeyboardCapitalization.Sentences,
) {
    var focused by remember { mutableStateOf(false) }
    val shape = RoundedCornerShape(12.dp)
    Column(
        Modifier.fillMaxWidth().heightIn(min = minHeight).clip(shape).border(if (focused) 2.dp else 1.dp, if (focused) Mts.BrandBlue else Mts.Line, shape).padding(horizontal = 16.dp, vertical = 10.dp),
    ) {
        Text(label, style = HqType.Caption.copy(fontWeight = androidx.compose.ui.text.font.FontWeight.Bold), color = Mts.InkMuted)
        BasicTextField(
            value, onChange, Modifier.fillMaxWidth().then(if (focus != null) Modifier.focusRequester(focus) else Modifier).onFocusChanged { focused = it.isFocused }, singleLine = singleLine,
            keyboardOptions = HqKeyboard.Sentences.copy(capitalization = capitalization, imeAction = if (singleLine) ImeAction.Next else ImeAction.Default), textStyle = HqType.Body.copy(color = Mts.Ink), cursorBrush = SolidColor(Mts.Ink),
            decorationBox = { inner -> Box { if (value.isEmpty() && hint != null) Text(hint, style = HqType.BodySm, color = Mts.InkMuted); inner() } },
        )
    }
}

@Composable
private fun Static(label: String, value: String) {
    val shape = RoundedCornerShape(12.dp)
    Row(Modifier.fillMaxWidth().heightIn(min = 56.dp).clip(shape).border(1.dp, Mts.Line, shape).padding(horizontal = 16.dp, vertical = 10.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Text(label, style = HqType.Caption.copy(fontWeight = androidx.compose.ui.text.font.FontWeight.Bold), color = Mts.InkMuted)
            Text(value, style = HqType.Body, color = Mts.Ink)
        }
    }
}

@Composable
private fun FolderField(folder: String, open: Boolean, folders: List<String>, onToggle: () -> Unit, onPick: (String) -> Unit) {
    val shape = RoundedCornerShape(12.dp)
    Column(Modifier.fillMaxWidth().clip(shape).border(1.dp, Mts.Line, shape)) {
        Row(Modifier.fillMaxWidth().heightIn(min = 56.dp).clickable(role = Role.Button, onClick = onToggle).padding(horizontal = 16.dp, vertical = 10.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(stringResource(R.string.capture_save_in), style = HqType.Caption.copy(fontWeight = androidx.compose.ui.text.font.FontWeight.Bold), color = Mts.InkMuted)
                Text(folder, style = HqType.Body, color = Mts.Ink, maxLines = 1, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis)
            }
            Icon(HqIcons.ChevronDown, null, Modifier.size(20.dp), tint = Mts.InkMuted)
        }
        if (open) Column(Modifier.heightIn(max = 200.dp).verticalScroll(rememberScrollState())) {
            folders.forEach { f -> Text(f.removePrefix("Notebooks/"), style = HqType.BodySm, color = if (f == folder) Mts.BrandGreen else Mts.Ink, modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(role = Role.Button) { onPick(f) }.padding(horizontal = 16.dp, vertical = 12.dp)) }
        }
    }
}

@Composable
private fun Pill(label: String, selected: Boolean, onClick: () -> Unit) {
    Box(
        Modifier.heightIn(min = 48.dp).clip(CircleShape).then(if (selected) Modifier.background(Mts.Surface200).border(1.dp, Mts.BrandGreen, CircleShape) else Modifier.border(1.dp, Mts.Line, CircleShape)).clickable(role = Role.RadioButton, onClick = onClick).padding(horizontal = 12.dp),
        contentAlignment = Alignment.Center,
    ) { Text(label, style = HqType.BodySmBold, color = Mts.Ink, maxLines = 1) }
}
