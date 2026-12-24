package example.hq.spike.share

import android.content.Intent
import android.net.Uri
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
import androidx.compose.foundation.text.KeyboardActions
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
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.lifecycleScope
import example.hq.spike.R
import example.hq.spike.ShellActivity
import example.hq.spike.data.ChatOutbox
import example.hq.spike.data.HqServices
import example.hq.spike.data.describeFile
import example.hq.spike.ui.chat.ComposerController
import example.hq.spike.ui.chat.blocks.Attachment
import example.hq.spike.ui.shell.HqIcons
import example.hq.spike.ui.shell.SheetBackHandler
import example.hq.spike.ui.shell.SheetMotion
import example.hq.spike.ui.shell.SheetScrim
import example.hq.spike.ui.shell.rememberSheetDrag
import example.hq.spike.ui.shell.sheetDrag
import example.hq.spike.ui.shell.Links
import example.hq.spike.ui.theme.HqTheme
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import example.hq.spike.voice.MainChat
import java.util.UUID
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import example.hq.spike.ui.theme.HqKeyboard
import example.hq.spike.ui.shell.LeaveTypedDialog

/**
 * Hand HQ something from another app: pictures, PDFs and other files shared to HQ, or a passage selected in any app and sent with
 * "Ask HQ". A small sheet shows what is going and takes a question; Send puts one message in the main chat (through the chat
 * outbox, so a busy chat or a missing network only delays it). Files upload while the sheet is open, so by the time the question
 * is typed they are usually ready.
 */
class ShareActivity : ComponentActivity() {
    private val files = mutableStateOf<List<SharedFile>>(emptyList())
    private val sending = mutableStateOf(false)
    private val slots = Semaphore(UPLOADS_AT_ONCE)
    /** The app that sent this: its name, else its package, else empty. Told to HQ so what came with the message reads as that app's content. */
    private var fromApp = ""

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge(statusBarStyle = SystemBarStyle.dark(android.graphics.Color.TRANSPARENT), navigationBarStyle = SystemBarStyle.dark(android.graphics.Color.TRANSPARENT))
        // Another app can send any extra to this exported screen; one that cannot be read is treated as not sent.
        val selected = if (intent.action == Intent.ACTION_PROCESS_TEXT) runCatching { intent.getCharSequenceExtra(Intent.EXTRA_PROCESS_TEXT)?.toString() }.getOrNull() else null
        val prefill = if (selected == null) runCatching { intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString() }.getOrNull().orEmpty() else ""
        fromApp = sendingApp()
        val uris = if (selected == null) sharedUris() else emptyList()
        if (selected.isNullOrBlank() && uris.isEmpty()) {
            Toast.makeText(applicationContext, getString(R.string.share_nothing_toast), Toast.LENGTH_LONG).show()
            finish()
            return
        }
        uris.forEach(::begin)
        setContent {
            HqTheme {
                ShareSheet(selected?.takeIf { it.isNotBlank() }, prefill, files.value, sending.value, onClose = ::finish, onRetry = ::retry, onDrop = ::drop, onSend = ::send)
            }
        }
    }

    /** Who handed this over, from the system's referrer. A guess at most: it only helps HQ say where the words came from, and it grants nothing. */
    private fun sendingApp(): String = runCatching {
        val pkg = referrer?.takeIf { it.scheme == "android-app" }?.host.orEmpty()
        if (pkg.isEmpty() || pkg == packageName) return@runCatching ""
        runCatching { packageManager.getApplicationLabel(packageManager.getApplicationInfo(pkg, 0)).toString() }.getOrDefault(pkg)
    }.getOrDefault("")

    /** The addresses another app shared, one or several, with the ones HQ must not read taken out. */
    @Suppress("DEPRECATION")
    private fun sharedUris(): List<Uri> {
        val found = runCatching {
            when (intent.action) {
                Intent.ACTION_SEND -> listOfNotNull(intent.getParcelableExtra<Uri>(Intent.EXTRA_STREAM))
                Intent.ACTION_SEND_MULTIPLE -> intent.getParcelableArrayListExtra<Uri>(Intent.EXTRA_STREAM).orEmpty()
                // Open with HQ: the one file the owner tapped, as a content address.
                Intent.ACTION_VIEW -> listOfNotNull(intent.data)
                else -> emptyList()
            }
        }.getOrDefault(emptyList())
        val ok = found.filter { ShareRules.readable(it.scheme, it.authority, packageName) }
        if (ok.size < found.size) Toast.makeText(applicationContext, getString(R.string.share_skipped_toast), Toast.LENGTH_LONG).show()
        return ok.take(ShareRules.MAX_FILES)
    }

    private fun begin(uri: Uri) {
        // The row is there at once and gets its name when the other app answers, so the sheet never waits on a slow one to open.
        val id = UUID.randomUUID().toString()
        files.value = files.value + SharedFile(id, uri, "", -1L, "", SharedStatus.Uploading)
        lifecycleScope.launch {
            val about = contentResolver.describeFile(uri)
            val reject = when { about.size == 0L -> SharedStatus.Empty; about.size > ComposerController.MAX_BYTES -> SharedStatus.TooBig; else -> null }
            change(id) { it.copy(name = about.name, size = about.size, mime = about.mime, status = reject ?: SharedStatus.Uploading) }
            if (reject == null) upload(id)
        }
    }

    private fun retry(id: String) {
        change(id) { it.copy(status = SharedStatus.Uploading) }
        upload(id)
    }

    private fun drop(id: String) {
        files.value = files.value.filter { it.id != id }
    }

    private fun upload(id: String) {
        val file = files.value.firstOrNull { it.id == id } ?: return
        val client = HqServices.get(applicationContext).client
        lifecycleScope.launch {
            val result = slots.withPermit {
                withContext(Dispatchers.IO) {
                    try {
                        Result.success(client.uploadFile(file.name, file.mime, file.size, ComposerController.MAX_BYTES.toLong()) { contentResolver.openInputStream(file.uri) })
                    } catch (e: Exception) {
                        Result.failure(e)
                    }
                }
            }
            result.onSuccess { saved -> change(id) { it.copy(status = SharedStatus.Ready, uploaded = saved) } }
                .onFailure { e -> change(id) { it.copy(status = if (e.message?.contains("over the limit") == true) SharedStatus.TooBig else SharedStatus.Failed) } }
        }
    }

    private fun change(id: String, edit: (SharedFile) -> SharedFile) {
        files.value = files.value.map { if (it.id == id) edit(it) else it }
    }

    private fun send(question: String, selected: String?) {
        if (sending.value) return
        sending.value = true
        val app = applicationContext
        val ready = files.value.mapNotNull { it.uploaded }
        val text = if (selected != null) {
            ShareRules.selectionMessage(question, selected, getString(R.string.share_default_selection), getString(R.string.share_selection_cut), getString(R.string.share_selection_label))
        } else {
            ShareRules.fileMessage(question, getString(R.string.share_default_files))
        }
        // Send was pressed, so the message goes even when the sheet is closed while the main chat is being looked up.
        lifecycleScope.launch(NonCancellable) {
            val services = HqServices.get(app)
            val where = withTimeoutOrNull(MAIN_LOOKUP_MS) { MainChat.lookup(app, services.client) } ?: MainChat.cached(app)
            val entry = ChatOutbox.Entry("local-" + UUID.randomUUID(), where, text, text, ready, System.currentTimeMillis(), shared = fromApp)
            if (services.chatOutbox.add(entry) != ChatOutbox.Added.Ok) {
                sending.value = false
                Toast.makeText(app, app.getString(R.string.share_full_toast), Toast.LENGTH_LONG).show()
                return@launch
            }
            services.chatSender.pump()
            Toast.makeText(app, app.getString(R.string.share_sent_toast), Toast.LENGTH_SHORT).show()
            if (isFinishing || isDestroyed) return@launch
            startActivity(Intent(this@ShareActivity, ShellActivity::class.java).putExtra(Links.EXTRA, "hq://chat").addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP))
            finish()
        }
    }

    private companion object {
        const val UPLOADS_AT_ONCE = 2
        const val MAIN_LOOKUP_MS = 2_000L
    }
}

internal enum class SharedStatus { Uploading, Ready, Failed, TooBig, Empty }

/** What the files allow: send, wait for an upload, or retry or remove one first. */
internal enum class SendGate { Go, Uploading, Fix, Nothing }

internal data class SharedFile(
    val id: String,
    val uri: Uri,
    val name: String,
    val size: Long,
    val mime: String,
    val status: SharedStatus,
    val uploaded: Attachment? = null,
)

private const val SCRIM_ALPHA = 0.62f
private const val QUESTION_LINES = 4
private const val QUESTION_LINES_SHORT = 2

@Composable
private fun ShareSheet(
    selected: String?, prefill: String, files: List<SharedFile>, sending: Boolean,
    onClose: () -> Unit, onRetry: (String) -> Unit, onDrop: (String) -> Unit, onSend: (String, String?) -> Unit,
) {
    var question by rememberSaveable { mutableStateOf(prefill) }
    val summarize = stringResource(R.string.share_ask_summarize)
    val keep = stringResource(R.string.share_ask_keep)
    val focusManager = LocalFocusManager.current
    val shape = RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp)
    val gate = ShareRules.gate(files.map { it.status })
    // A passage needs no upload; files need at least one that went up, none still going and none left failed.
    val canSend = !sending && (if (selected != null) true else gate == SendGate.Go)
    val dirty = question.isNotBlank() && question != prefill
    var leaving by rememberSaveable { mutableStateOf(false) }
    val drag = rememberSheetDrag(onClose)
    // Back and Close ask before they throw typed words away; with nothing typed they just close.
    SheetBackHandler(drag, enabled = !dirty)
    BackHandler(enabled = dirty) { leaving = true }
    Box(Modifier.fillMaxSize()) {
        // A tap outside closes the sheet only while nothing is typed; after that it just puts the keyboard away. A drag follows the same rule.
        SheetScrim(drag, strength = SCRIM_ALPHA, onTap = { if (dirty) focusManager.clearFocus() else drag.dismiss() })
        Column(
            Modifier.align(Alignment.BottomCenter).statusBarsPadding().padding(top = 8.dp).fillMaxWidth().sheetDrag(drag, enabled = !dirty).clip(shape).background(Mts.Surface100).clickable(interactionSource = remember { MutableInteractionSource() }, indication = null) {}
                .imePadding().navigationBarsPadding().padding(start = 16.dp, end = 16.dp, top = 12.dp, bottom = 16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Box(Modifier.align(Alignment.CenterHorizontally).width(32.dp).heightIn(min = 4.dp).clip(RoundedCornerShape(2.dp)).background(Mts.Line))
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(stringResource(R.string.share_title), style = HqType.H2, color = Mts.Ink, modifier = Modifier.weight(1f))
                Box(Modifier.size(48.dp).clickable(role = Role.Button, onClickLabel = stringResource(R.string.share_close), onClick = { if (dirty) leaving = true else onClose() }), contentAlignment = Alignment.Center) { Icon(HqIcons.Close, null, Modifier.size(24.dp), tint = Mts.Ink) }
            }
            Column(Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                if (selected != null) {
                    val shown = remember(selected) { ShareRules.clip(selected).first }
                    Text(shown, style = HqType.BodySm, color = Mts.InkMuted, maxLines = 8, overflow = TextOverflow.Ellipsis, modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).border(1.dp, Mts.Hairline, RoundedCornerShape(12.dp)).padding(12.dp))
                }
                files.forEach { f -> FileRow(f, onRetry = { onRetry(f.id) }, onDrop = { onDrop(f.id) }) }
            }
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                AskChip(stringResource(R.string.share_chip_summarize)) { question = summarize }
                AskChip(stringResource(R.string.share_chip_keep)) { question = keep }
            }
            // "Ask HQ" on a passage is a question: the keyboard is up on the field. Files may just be sent, so there it waits for a tap.
            QuestionField(question, { question = it }, stringResource(if (selected != null) R.string.share_question_hint_selection else R.string.share_question_hint_files), focusAtStart = selected != null, canSend = canSend) { onSend(question, selected) }
            Box(
                Modifier.fillMaxWidth().heightIn(min = 48.dp).clip(CircleShape).background(if (canSend) Mts.BrandGreen else Mts.Surface200).clickable(enabled = canSend, role = Role.Button) { onSend(question, selected) }.padding(horizontal = 20.dp, vertical = 8.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    stringResource(if (sending) R.string.share_sending else if (selected == null && gate == SendGate.Uploading) R.string.share_uploading else if (selected == null && gate == SendGate.Fix) R.string.share_fix_files else R.string.share_send),
                    style = HqType.BodySmBold, color = if (canSend) Mts.OnGreen else Mts.InkMuted, textAlign = TextAlign.Center,
                )
            }
        }
        if (leaving) LeaveTypedDialog(onKeep = { leaving = false }, onDiscard = onClose)
    }
}

@Composable
private fun FileRow(f: SharedFile, onRetry: () -> Unit, onDrop: () -> Unit) {
    val shape = RoundedCornerShape(12.dp)
    val problem = when (f.status) {
        SharedStatus.Failed -> stringResource(R.string.share_file_failed)
        SharedStatus.TooBig -> stringResource(R.string.share_file_too_big)
        SharedStatus.Empty -> stringResource(R.string.share_file_empty)
        else -> null
    }
    Row(Modifier.fillMaxWidth().clip(shape).border(1.dp, Mts.Hairline, shape).padding(start = 12.dp), verticalAlignment = Alignment.CenterVertically) {
        Icon(HqIcons.File, null, Modifier.size(20.dp), tint = Mts.BrandBlue)
        Column(Modifier.weight(1f).padding(horizontal = 12.dp, vertical = 8.dp)) {
            Text(f.name, style = HqType.BodySmBold, color = Mts.Ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(
                problem ?: stringResource(if (f.status == SharedStatus.Ready) R.string.share_file_ready else R.string.share_file_uploading),
                style = HqType.Caption, color = if (problem != null) Mts.DangerText else Mts.InkMuted,
            )
        }
        if (f.status == SharedStatus.Failed) Box(Modifier.heightIn(min = 48.dp).clickable(role = Role.Button, onClick = onRetry).padding(horizontal = 12.dp), contentAlignment = Alignment.Center) {
            Text(stringResource(R.string.share_retry), style = HqType.BodySmBold, color = Mts.BrandBlue)
        }
        Box(Modifier.size(48.dp).clickable(role = Role.Button, onClickLabel = stringResource(R.string.share_remove), onClick = onDrop), contentAlignment = Alignment.Center) {
            Icon(HqIcons.Close, null, Modifier.size(20.dp), tint = Mts.InkMuted)
        }
    }
}

/** A tap fills the question box with a request the owner can still change before sending. */
@Composable
private fun AskChip(label: String, onClick: () -> Unit) {
    Box(Modifier.heightIn(min = 48.dp).clip(CircleShape).border(1.dp, Mts.Line, CircleShape).clickable(role = Role.Button, onClick = onClick).padding(horizontal = 16.dp), contentAlignment = Alignment.Center) {
        Text(label, style = HqType.BodySmBold, color = Mts.Ink)
    }
}

@Composable
private fun QuestionField(value: String, onChange: (String) -> Unit, hint: String, focusAtStart: Boolean, canSend: Boolean, onSend: () -> Unit) {
    var focused by remember { mutableStateOf(false) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { if (focusAtStart) runCatching { focus.requestFocus() } }
    val shape = RoundedCornerShape(12.dp)
    Box(Modifier.fillMaxWidth().heightIn(min = 56.dp).clip(shape).border(if (focused) 2.dp else 1.dp, if (focused) Mts.BrandBlue else Mts.Line, shape).padding(horizontal = 16.dp, vertical = 14.dp)) {
        if (value.isEmpty()) Text(hint, style = HqType.Body, color = Mts.InkMuted)
        BasicTextField(
            value, onChange, Modifier.fillMaxWidth().focusRequester(focus).onFocusChanged { focused = it.isFocused }, textStyle = HqType.Body.copy(color = Mts.Ink), cursorBrush = SolidColor(Mts.Ink),
            // A long shared text scrolls inside the box, so the files above and Send below stay in sight.
            maxLines = if (LocalConfiguration.current.screenHeightDp < SheetMotion.SHORT_SCREEN_DP) QUESTION_LINES_SHORT else QUESTION_LINES,
            // The keyboard's own Send key sends, as it does in the voice sheet.
            keyboardOptions = HqKeyboard.Sentences.copy(imeAction = ImeAction.Send),
            keyboardActions = KeyboardActions(onSend = { if (canSend) onSend() }),
        )
    }
}
