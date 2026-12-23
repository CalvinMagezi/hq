package example.hq.spike.voice

import android.Manifest
import android.app.KeyguardManager
import example.hq.spike.measure.Counter
import example.hq.spike.measure.Counters
import android.content.ActivityNotFoundException
import android.content.Context
import android.net.Uri
import android.os.SystemClock
import example.hq.spike.ui.shell.Links
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import example.hq.spike.ui.chat.WordFixRow
import example.hq.spike.ui.chat.underlineFixes
import example.hq.spike.ui.chat.without
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import example.hq.spike.ui.shell.Haptic
import example.hq.spike.ui.shell.rememberHaptic
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import example.hq.spike.R
import example.hq.spike.download.DlState
import example.hq.spike.download.Downloads
import example.hq.spike.download.Item
import example.hq.spike.download.LargeDownload
import example.hq.spike.download.Op
import example.hq.spike.download.perform
import example.hq.spike.ui.download.DownloadDialogs
import example.hq.spike.ui.download.DownloadRow
import example.hq.spike.ui.shell.Words
import example.hq.spike.ui.shell.rememberWords
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import androidx.lifecycle.lifecycleScope
import example.hq.spike.data.AppLock
import example.hq.spike.data.HqServices
import example.hq.spike.ui.theme.HqTheme
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.Mts
import example.hq.spike.ui.theme.HqKeyboard

/**
 * The sheet holding Home opens. It hears one request, shows the reply as it arrives, and listens again
 * on a tap. Audio is recognised on the phone by [VoiceSession]; only the final words go to HQ's chat.
 */
class VoiceActivity : ComponentActivity() {
    private lateinit var session: VoiceSession
    private val unlocked = androidx.compose.runtime.mutableStateOf(false)
    /** The unlock prompt is up; the sheet stays while it is, since the prompt itself hides the sheet. */
    private var dismissing = false
    /** A press (the first open or a new intent) waits for onResume to start. */
    private var askOnResume = false

    /** App info is open over the sheet; leaving for it must not close the sheet, and coming back re-reads the microphone. */
    private var awayToSettings = false
    private var rationaleBefore = false
    private var askedAt = 0L

    private val askMic = registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        val after = shouldShowRequestPermissionRationale(Manifest.permission.RECORD_AUDIO)
        when (MicAsk.outcome(granted, rationaleBefore, after, SystemClock.elapsedRealtime() - askedAt)) {
            MicOutcome.Granted -> session.listen()
            MicOutcome.Needed -> session.micNeeded()
            MicOutcome.Blocked -> session.micBlocked()
            MicOutcome.Dismissed -> Unit
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge(statusBarStyle = SystemBarStyle.dark(android.graphics.Color.TRANSPARENT), navigationBarStyle = SystemBarStyle.dark(android.graphics.Color.TRANSPARENT))
        HqServices.ensureHubRunning(this)
        val services = HqServices.get(applicationContext)
        session = VoiceSession(applicationContext, lifecycleScope, services.connection)
        setContent {
            HqTheme {
                val state by session.state.collectAsState()
                val downloads by Downloads.states.collectAsState()
                androidx.compose.runtime.LaunchedEffect(state.phase == VoicePhase.Thinking || state.phase == VoicePhase.LookingUp) {
                    if (state.phase == VoicePhase.Thinking || state.phase == VoicePhase.LookingUp) {
                        window.addFlags(android.view.WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
                        kotlinx.coroutines.delay(SCREEN_ON_MS)
                    }
                    window.clearFlags(android.view.WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
                }
                // HQ needs more than a quick look: the chat is where that work shows, so the sheet goes there by itself.
                androidx.compose.runtime.LaunchedEffect(state.handover, state.threadId) {
                    val chat = state.threadId
                    if (state.handover && chat != null) openChat(chat)
                }
                val item = remember { VoiceModels(applicationContext).item() }
                if (unlocked.value) VoiceSheet(state, downloads[item.id] ?: DlState.Ready, item, onOp = { op -> session.engine().perform(op) }, engine = { Downloads.get(item.id) }, onMic = ::micPressed, onClose = ::finish, onSettings = ::openAppInfo, onOpenChat = ::openChat, onType = ::typeInstead, onDontSend = session::dontSend, onSendAgain = session::sendAgain, onDropScreen = session::dropScreen, onShareText = session::shareText, onDropText = session::dropText, onScreenHint = ::openAssistSettings, onSend = session::send, onDropPicture = session::dropPicture, onEdit = session::edit, onUndo = session::undo, onStartOver = session::startOver)
            }
        }
        askOnResume = true
        VoiceEngines.speechReady(this).want()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        askOnResume = true
    }

    /** The unlock prompt can only be asked for by an activity that is showing, so a press is handled here. */
    override fun onResume() {
        super.onResume()
        if (awayToSettings) {
            awayToSettings = false
            // Settings may have been open for a while: the sheet asks for the unlock again if one is due, as it does for a fresh press.
            unlockThen { if (AssistantRole.micAllowed(this)) session.listen() else session.micBlocked(still = true) }
            return
        }
        if (!askOnResume || dismissing) return
        askOnResume = false
        // Words left unsent come back and wait; only an empty sheet listens at once.
        unlockThen { if (!session.restore()) micPressed() }
    }

    override fun onStop() {
        super.onStop()
        // Nothing listens once the sheet is gone: the microphone is only ever open in front of the owner.
        session.quiet()
        if (!isChangingConfigurations) VoiceEngines.speechReady(this).left()
        if (!isChangingConfigurations && !dismissing && !awayToSettings) finish()
    }

    override fun onDestroy() {
        super.onDestroy()
        session.close()
    }

    private fun micPressed() {
        val granted = ContextCompat.checkSelfPermission(this, Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED
        if (granted) return session.micPressed()
        val phase = session.state.value.phase
        if (phase == VoicePhase.MicBlocked) return session.micBlocked()
        val askedBefore = AssistantRole.micAsked(this)
        if (MicAsk.shouldShowReason(granted = false, askedBefore = askedBefore, phase = phase)) {
            return session.micNeeded()
        }
        if (!MicAsk.canLaunchDialog(granted = false, askedBefore = askedBefore, phase = phase)) return
        rationaleBefore = shouldShowRequestPermissionRationale(Manifest.permission.RECORD_AUDIO)
        askedAt = SystemClock.elapsedRealtime()
        AssistantRole.markMicAsked(this)
        askMic.launch(Manifest.permission.RECORD_AUDIO)
    }

    /** The chat this question is in, in the main app. Closing the sheet does not stop the answer. */
    private fun openChat(id: String) {
        val link = "hq://chat/$id"
        session.chatOpened()
        startActivity(Intent(this, example.hq.spike.ShellActivity::class.java).setData(Uri.parse(link)).putExtra(Links.EXTRA, link).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP))
        finish()
    }

    /** Android's assistant page, where the owner turns on "use text from screen". Coming back listens again, as it does from App info. */
    private fun openAssistSettings() {
        awayToSettings = true
        if (!example.hq.spike.ui.settings.PhoneIntents.startFirst(this, AssistantRole.settingsTries(this))) awayToSettings = false
    }

    private fun openAppInfo() {
        awayToSettings = true
        try {
            startActivity(AssistantRole.appInfo(this))
        } catch (e: ActivityNotFoundException) {
            awayToSettings = false
        }
    }

    /** Type instead: the sheet closes and Chat opens with the keyboard up. The microphone is never opened for it. */
    private fun typeInstead() {
        startActivity(Intent(this, example.hq.spike.ShellActivity::class.java).setData(Uri.parse("hq://chat?compose=1")).putExtra(Links.EXTRA, "hq://chat?compose=1").addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP))
        finish()
    }

    /** HQ's notes and tasks are never shown or heard over the lock screen: the owner unlocks first. */
    private fun unlockThen(then: () -> Unit) {
        val keyguard = getSystemService(KeyguardManager::class.java)
        if (!keyguard.isKeyguardLocked) {
            if (!appLockAllows()) return toLock()
            unlocked.value = true
            return then()
        }
        unlocked.value = false
        dismissing = true
        keyguard.requestDismissKeyguard(this, object : KeyguardManager.KeyguardDismissCallback() {
            override fun onDismissSucceeded() {
                dismissing = false
                Counters.get(this@VoiceActivity).bump(Counter.LockedUnlocked)
                if (!appLockAllows()) return toLock()
                unlocked.value = true
                then()
            }

            override fun onDismissCancelled() = gaveUp()

            override fun onDismissError() = gaveUp()
        })
    }

    /** The sheet shows HQ's replies, so with a PIN set it opens only under a live unlock, like every other screen of the app. */
    private fun appLockAllows(): Boolean =
        AppLock.mayOpenSheet(AppLock.wasSet(this), AppLock.token != null, AppLock.leftAt, System.currentTimeMillis(), AppLock.awayMinutes)

    /** The PIN is asked for in the app: the sheet steps aside and the shell shows the lock. The microphone was never opened. */
    private fun toLock() {
        startActivity(Intent(this, example.hq.spike.ShellActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP))
        finish()
    }

    private fun gaveUp() {
        Counters.get(this).bump(Counter.LockedCancelled)
        dismissing = false
        finish()
    }


    companion object {
        fun intent(context: Context): Intent = Intent(context, VoiceActivity::class.java)

    }
}

/** The sheet. While there is no model on the phone the shared download row and its asks sit where the round button does. */
@Composable
internal fun VoiceSheet(state: VoiceState, dl: DlState, item: Item, onOp: (Op) -> Unit, engine: () -> LargeDownload?, onMic: () -> Unit, onClose: () -> Unit, onSettings: () -> Unit = {}, onOpenChat: (String) -> Unit = {}, onType: () -> Unit = {}, onDontSend: () -> Unit = {}, onSendAgain: () -> Unit = {}, onDropScreen: () -> Unit = {}, onShareText: () -> Unit = {}, onDropText: () -> Unit = {}, onScreenHint: () -> Unit = {}, onSend: (String) -> Unit = {}, onDropPicture: () -> Unit = {}, onEdit: (String, Int, Int) -> Unit = { _, _, _ -> }, onUndo: () -> Unit = {}, onStartOver: () -> Unit = {}) {
    val w = rememberWords()
    val haptic = rememberHaptic()
    val undoCd = w.s(R.string.voice_undo_cd)
    // A tick when the microphone is really open (opening takes up to a second), and a firmer one when the words land in the box.
    var lastPhase by remember { mutableStateOf(state.phase) }
    LaunchedEffect(state.phase) {
        if (state.phase == VoicePhase.Listening) haptic(Haptic.Tick)
        if (lastPhase == VoicePhase.Listening && state.phase == VoicePhase.Checking) haptic(Haptic.Confirm)
        lastPhase = state.phase
    }
    val needsModel = state.phase == VoicePhase.NeedsModel || state.phase == VoicePhase.Downloading
    // While words wait to be checked or sent, a tap outside must not drop the sheet; Back still closes it, and the words are kept.
    Box(Modifier.fillMaxSize().background(Mts.Surface000.copy(alpha = SCRIM_ALPHA)).clickable(onClick = { if (state.phase != VoicePhase.Checking && state.draft.isBlank()) onClose() }), contentAlignment = Alignment.BottomCenter) {
        Column(
            Modifier.fillMaxWidth().clip(RoundedCornerShape(topStart = SHEET_RADIUS.dp, topEnd = SHEET_RADIUS.dp)).background(Mts.Surface100)
                .clickable(enabled = false, onClick = {}).imePadding().navigationBarsPadding().padding(SHEET_PADDING.dp),
            verticalArrangement = Arrangement.spacedBy(GAP.dp),
        ) {
            // What the sheet says can grow past a small screen, so it is the part that scrolls: the box and the buttons under it always stay in reach.
            Column(Modifier.fillMaxWidth().weight(1f, fill = false).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(GAP.dp)) {
                Text(VoiceWords.label(w, state), style = HqType.Caption, color = Mts.InkMuted, modifier = Modifier.semantics { heading(); liveRegion = LiveRegionMode.Polite })
                VoiceWords.body(w, state.phase, dl)?.let { Text(it, style = HqType.BodySm, color = Mts.Ink) }
                if (state.heard.isNotBlank() && state.phase !in COMPOSING) Text(state.heard, style = HqType.BodyBold, color = Mts.Ink, maxLines = HEARD_LINES, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis)
                state.screen?.let { ScreenChip(it, w.s(R.string.voice_screen_drop), onDropScreen) }
                state.picture?.let { app -> ScreenChip(if (app.isBlank()) w.s(R.string.voice_picture) else w.s(R.string.voice_picture_app, app), w.s(R.string.voice_picture_drop), onDropPicture) }
                state.textOffer?.takeIf { !needsModel && state.phase !in WORKING_PHASES && state.phase != VoicePhase.WaitingForHq }?.let { offer ->
                    val app = offer.app.takeIf { it.isNotBlank() }
                    if (state.textShared) {
                        ScreenChip(if (app == null) w.s(R.string.voice_text_shared) else w.s(R.string.voice_text_shared_app, app), w.s(R.string.voice_text_drop), onDropText)
                    } else {
                        SheetButton(if (app == null) w.s(R.string.voice_share_text) else w.s(R.string.voice_share_text_app, app), onClick = onShareText)
                    }
                }
                if (state.textLeftOut) Text(w.s(R.string.voice_text_left_out), style = HqType.BodySm, color = Mts.InkMuted)
                if (state.moneyTextLeftOut) Text(w.s(R.string.voice_text_money_left_out), style = HqType.BodySm, color = Mts.InkMuted)
                if (state.screenHint && !needsModel) {
                    Text(w.s(R.string.voice_screen_hint), style = HqType.BodySm, color = Mts.InkMuted)
                    SheetButton(w.s(R.string.assist_open_android), onClick = onScreenHint)
                }
                if (state.reply.isNotBlank()) {
                    Text(state.reply, style = HqType.Body, color = Mts.Ink, modifier = Modifier.heightIn(max = REPLY_MAX_HEIGHT.dp).verticalScroll(rememberScrollState()))
                }
                if (state.phase == VoicePhase.Listening && state.cold && !state.slowLoad) Text(w.s(R.string.voice_cold_line), style = HqType.BodySm, color = Mts.InkMuted)
                if (state.reconnecting && state.phase in WORKING_PHASES) Text(w.s(R.string.voice_reconnecting_line), style = HqType.BodySm, color = Mts.InkMuted)
                if (state.queued) Text(w.s(R.string.voice_queued_line), style = HqType.BodySm, color = Mts.Ink)
                if (state.needsOk) Text(w.s(R.string.voice_needs_ok_line), style = HqType.BodySm, color = Mts.Ink)
                if (state.afterClose && state.phase == VoicePhase.Idle && state.heard.isBlank()) Text(w.s(R.string.voice_next_open), style = HqType.BodySm, color = Mts.InkMuted)
                state.problem?.let { Problem(it) }
                if (state.phase == VoicePhase.MicBlocked) Text(w.s(R.string.assist_mic_taps), style = HqType.BodySm, color = Mts.InkMuted)
            }
            if (needsModel) {
                DownloadRow(item, dl, onOp)
                DownloadDialogs(item, dl, engine)
                if (state.phase == VoicePhase.NeedsModel) TextButton(onClose, Modifier.heightIn(min = 48.dp)) { Text(stringResource(R.string.confirm_not_now), style = HqType.BodyBold, color = Mts.InkMuted) }
            } else {
                if (state.restored && state.phase == VoicePhase.Checking) Text(w.s(R.string.voice_draft_back), style = HqType.BodySm, color = Mts.InkMuted)
                if (state.phase in TYPING_PHASES || state.phase in LISTENING_PHASES) TypeBox(state, w.s(R.string.voice_type_hint), w.s(R.string.voice_act_send), onSend, onEdit, onMic)
                if (state.phase == VoicePhase.MicBlocked) {
                    SheetButton(w.s(R.string.assist_open_android), onClick = onSettings)
                    SheetButton(w.s(R.string.voice_ask_again), onClick = onMic)
                } else {
                    val chat = state.threadId?.takeIf { state.phase != VoicePhase.Idle || state.reply.isNotBlank() || state.afterClose || state.queued }
                    val stack = androidx.compose.ui.platform.LocalDensity.current.fontScale >= STACK_FONT_SCALE
                    // Words in the box: Undo takes back the last thing said, the round button adds more, Start over begins again.
                    val composing = state.draft.isNotBlank() && (state.phase == VoicePhase.Checking || state.phase == VoicePhase.Idle)
                    if (state.phase == VoicePhase.WaitingForHq) {
                        SheetButton(w.s(R.string.voice_dont_send), onClick = onDontSend)
                    } else if (composing) {
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(GAP.dp), verticalAlignment = Alignment.CenterVertically) {
                            Box(Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
                                if (state.canUndo) TextButton(onUndo, Modifier.heightIn(min = 48.dp).semantics { contentDescription = undoCd }) { Text(w.s(R.string.voice_undo), style = HqType.BodyBold, color = Mts.Ink) }
                            }
                            MicButton(w, state, onMic)
                            Box(Modifier.weight(1f), contentAlignment = Alignment.CenterEnd) { SheetButton(w.s(R.string.voice_start_over), Modifier, onStartOver) }
                        }
                        chat?.let { id -> SheetButton(w.s(R.string.voice_open_chat)) { onOpenChat(id) } }
                    } else if (chat != null && !stack) {
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(GAP.dp), verticalAlignment = Alignment.CenterVertically) {
                            MicButton(w, state, onMic)
                            SheetButton(w.s(R.string.voice_open_chat), Modifier.weight(1f)) { onOpenChat(chat) }
                        }
                    } else {
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.Center) { MicButton(w, state, onMic) }
                        chat?.let { SheetButton(w.s(R.string.voice_open_chat)) { onOpenChat(it) } }
                    }
                    if (state.phase == VoicePhase.Idle && state.problem != null && state.heard.isNotBlank()) SheetButton(w.s(R.string.voice_send_again), onClick = onSendAgain)
                }
                val offerType = state.phase == VoicePhase.MicNeeded || state.phase == VoicePhase.MicBlocked || state.silent >= 2
                if (offerType) SheetButton(w.s(R.string.voice_type_instead), onClick = onType)
            }
        }
    }
}

/** A problem line: amber with an icon, so it is not told by colour alone. */
@Composable
private fun Problem(text: String) {
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.Top) {
        androidx.compose.material3.Icon(example.hq.spike.ui.shell.HqIcons.Warning, null, Modifier.size(20.dp), tint = Mts.Amber)
        Text(text, style = HqType.BodySm, color = Mts.Ink)
    }
}

/**
 * The question as words, one box for all of it: what the microphone heard, what was typed, and what was added after. The cursor is
 * where the next thing said will go, so a misheard name can be fixed or a forgotten sentence put in the middle. While the
 * microphone is open the words show here as they come and cannot be edited; touching them says that is enough and ends listening.
 * Send is on the keyboard's action key too.
 */
@Composable
private fun TypeBox(state: VoiceState, hint: String, send: String, onSend: (String) -> Unit, onEdit: (String, Int, Int) -> Unit, onDone: () -> Unit) {
    val live = state.phase in LISTENING_PHASES
    // The box takes words from outside only when the revision moves; what is typed stays in the field's own value.
    var field by remember(state.rev) { mutableStateOf(TextFieldValue(state.draft, TextRange(state.cursor.coerceIn(0, state.draft.length)))) }
    val context = androidx.compose.ui.platform.LocalContext.current
    val words = remember { PersonalWords.get(context) }
    var fixes by remember { mutableStateOf(emptyList<online.agenthq.lexicon.WordFix>()) }
    // Looked over once the words are all in, never while the microphone is open.
    androidx.compose.runtime.LaunchedEffect(state.rev, live) { fixes = if (live || state.draft.isBlank()) emptyList() else words.fixes(state.draft, 0, state.draft.length) }
    val sendWords: (String) -> Unit = { text -> if (example.hq.spike.ui.chat.SecretGuard.find(text) == null) words.learn(text); onSend(text) }
    val shown = if (live) emptyList() else fixes.filter { it.placeIn(field.text) != null }
    if (shown.isNotEmpty()) WordFixRow(
        shown,
        onAccept = { fix, option ->
            fix.placeIn(field.text)?.let { here ->
                val text = field.text.replaceRange(here.start, here.end, option)
                val cursor = here.start + option.length
                field = TextFieldValue(text, TextRange(cursor))
                fixes = fixes - fix
                onEdit(text, cursor, cursor)
            }
        },
        onReject = { fix, option -> words.reject(fix.heard, option); fixes = fixes.without(fix, option) },
    )
    Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(Mts.Surface200), verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.weight(1f).padding(horizontal = 12.dp, vertical = 12.dp)) {
            if (live) {
                // The box stops growing before it pushes Done off the sheet, and follows the last words said.
                val scroll = rememberScrollState()
                LaunchedEffect(state.draft, scroll.maxValue) { scroll.scrollTo(scroll.maxValue) }
                Text(state.draft, style = HqType.Body, color = Mts.Ink, modifier = Modifier.fillMaxWidth().clickable(role = Role.Button, onClick = onDone).heightIn(max = BOX_MAX_HEIGHT.dp).verticalScroll(scroll))
            } else {
                if (field.text.isEmpty()) Text(hint, style = HqType.Body, color = Mts.InkMuted)
                androidx.compose.foundation.text.BasicTextField(
                    field, { field = it; onEdit(it.text, it.selection.start, it.selection.end) }, Modifier.fillMaxWidth().heightIn(max = BOX_MAX_HEIGHT.dp), textStyle = HqType.Body.copy(color = Mts.Ink), cursorBrush = androidx.compose.ui.graphics.SolidColor(Mts.Ink),
                    visualTransformation = underlineFixes(shown),
                    keyboardOptions = HqKeyboard.Sentences.copy(imeAction = androidx.compose.ui.text.input.ImeAction.Send),
                    keyboardActions = androidx.compose.foundation.text.KeyboardActions(onSend = { sendWords(field.text) }),
                )
            }
        }
        val ready = !live && field.text.isNotBlank()
        TextButton({ sendWords(field.text) }, Modifier.heightIn(min = 48.dp), enabled = ready) { Text(send, style = HqType.BodyBold, color = if (ready) Mts.Ink else Mts.InkMuted) }
    }
}

/** What the question will say is on screen, with an x to leave it out. The words are the page's own title or its site, never the screen's text. */
@Composable
private fun ScreenChip(label: String, dropLabel: String, onDrop: () -> Unit) {
    Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(Mts.Surface200), verticalAlignment = Alignment.CenterVertically) {
        Text(label, style = HqType.BodySm, color = Mts.Ink, maxLines = 2, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis, modifier = Modifier.weight(1f).padding(start = 12.dp, top = 4.dp, bottom = 4.dp))
        Box(Modifier.size(48.dp).clickable(role = Role.Button, onClickLabel = dropLabel, onClick = onDrop), contentAlignment = Alignment.Center) {
            androidx.compose.material3.Icon(example.hq.spike.ui.shell.HqIcons.Close, dropLabel, Modifier.size(20.dp), tint = Mts.Ink)
        }
    }
}

@Composable
private fun SheetButton(label: String, modifier: Modifier = Modifier.fillMaxWidth(), onClick: () -> Unit) {
    TextButton(onClick, modifier.heightIn(min = 48.dp)) { Text(label, style = HqType.BodyBold, color = Mts.Ink) }
}

@Composable
private fun MicButton(w: Words, state: VoiceState, onMic: () -> Unit) {
    val live = state.phase == VoicePhase.Listening
    val action = VoiceWords.action(w, state)
    // Large text gets a larger button, up to half as big again, so its word is not cut by the circle.
    val size = MIC_SIZE * androidx.compose.ui.platform.LocalDensity.current.fontScale.coerceIn(1f, MIC_GROWS)
    Box(
        Modifier.size(size.dp).clip(CircleShape).background(if (live) Mts.BrandBlue else Mts.Surface200)
            .clickable(role = Role.Button, onClickLabel = VoiceWords.actionSpoken(w, state), onClick = onMic),
        contentAlignment = Alignment.Center,
    ) {
        Text(action, style = HqType.Caption, color = if (live) Mts.Surface000 else Mts.Ink, textAlign = androidx.compose.ui.text.style.TextAlign.Center)
    }
}

private val TYPING_PHASES = setOf(VoicePhase.Idle, VoicePhase.ModelReady, VoicePhase.Stopped, VoicePhase.Checking, VoicePhase.MicNeeded, VoicePhase.MicBlocked)
/** The microphone is opening or open: the words show in the box as they come, and touching them says that is enough. */
private val LISTENING_PHASES = setOf(VoicePhase.Preparing, VoicePhase.Listening)
/** Phases where the words live in the box, not in a line above it. */
private val COMPOSING = setOf(VoicePhase.Checking) + LISTENING_PHASES
private const val STACK_FONT_SCALE = 1.5f
private val WORKING_PHASES = setOf(VoicePhase.Thinking, VoicePhase.LookingUp, VoicePhase.Answering)
private const val SCREEN_ON_MS = 30_000L
private const val SCRIM_ALPHA = 0.5f
private const val SHEET_RADIUS = 20
private const val SHEET_PADDING = 20
private const val GAP = 12
private const val REPLY_MAX_HEIGHT = 280
private const val MIC_SIZE = 72
private const val MIC_GROWS = 1.5f
/** About seven lines; with the keyboard up on a small phone the buttons under the box are still on screen. */
private const val BOX_MAX_HEIGHT = 176
/** The question above the answer is a reminder of what was asked; the chat has all of it. */
private const val HEARD_LINES = 4
