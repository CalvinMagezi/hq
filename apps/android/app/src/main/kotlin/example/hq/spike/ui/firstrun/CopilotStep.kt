package example.hq.spike.ui.firstrun

import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import example.hq.spike.bridge.BridgeSupervisor
import example.hq.spike.bridge.CopilotState
import example.hq.spike.data.HqServices
import example.hq.spike.ui.chat.Spinner
import example.hq.spike.ui.theme.HqType
import example.hq.spike.ui.theme.codeSize
import example.hq.spike.ui.theme.Mts
import kotlinx.coroutines.delay

/** Every string the Copilot connection shows. What went wrong, and what to do about it, is hq's own wording (see `CopilotState.Failed`). */
object CopilotWords {
    const val ENTRY = "Connect GitHub Copilot"
    const val ENTRY_NOTE = "Sign in with GitHub on this phone. Works for a personal Copilot plan or one from your organization."
    const val TITLE = "Connect GitHub Copilot"
    const val BODY = "HQ asks GitHub for a short code. You type it on GitHub, and your Copilot seat becomes HQ's AI. Nothing goes anywhere else, and the sign-in stays sealed on this phone."
    const val GET_CODE = "Get my code"
    const val COMPANY = "My company has its own GitHub address"
    const val HOST_LABEL = "Company GitHub address"
    const val HOST_HINT = "yourcompany.ghe.com"
    const val HOST_NOTE = "Only for an organization that signs in at a name.ghe.com address. Most do not need this."
    const val STARTING = "Starting HQ..."
    const val CODE_TITLE = "Type this code on GitHub"
    const val OPEN_GITHUB = "Open GitHub"
    const val COPY_CODE = "Copy code"
    const val COPIED = "Code copied."
    const val WAITING = "Waiting for you to approve it on GitHub..."
    const val CHECKING = "Checking your Copilot seat..."
    const val SAVING = "Sealing the sign-in on this phone..."
    const val DONE_TITLE = "GitHub Copilot is connected"
    const val DONE_LINE = "Your Copilot seat works and the sign-in is sealed on this phone."
    const val USAGE = "Your Copilot plan pays for what HQ does here."
    const val TRY_AGAIN = "Try again"
    const val CANCEL = "Cancel"
    const val SLOW = "HQ did not start in time. Nothing changed."
    const val SLOW_NEXT = "Start again. If it keeps happening, restart the phone."
    const val RESTORED_NO_KEY = "Your backup does not carry AI sign-ins. Connect GitHub Copilot, or add a key, to get HQ answering again."

    fun model(model: String) = if (model.isBlank()) "HQ will use the model your plan offers at the lowest cost." else "HQ will use $model."
    fun expires(left: String) = "The code works for another $left."
}

/** The pure parts of the connection, so they can be tested without a phone. */
object CopilotLogic {
    /** How long hq gets to start before the screen gives up. */
    const val START_WAIT_MS = 30_000L

    /**
     * The address a person typed for a company GitHub, as the bare host: `https://Acme.ghe.com/` becomes `acme.ghe.com`.
     * Blank means github.com (null). Whether the host is a real one is for hq to say: it names a bad one itself.
     */
    fun host(typed: String): String? {
        val bare = typed.trim().lowercase().removePrefix("https://").removePrefix("http://").substringBefore('/').trim()
        return bare.ifEmpty { null }
    }

    /** "7:05" for what is left of the code's life. Never negative. */
    fun countdown(endsAt: Long, now: Long): String {
        val total = ((endsAt - now).coerceAtLeast(0L) + 999L) / 1000L
        return "${total / 60}:${(total % 60).toString().padStart(2, '0')}"
    }

    /** True while the person should not be able to leave: the token is being sealed and written. */
    fun lockedFor(state: CopilotState): Boolean = state is CopilotState.Saving

    /** A refused company address is the one failure where the address field should be open when the person tries again. */
    fun showsAddress(reason: String?): Boolean = reason == "bad_host"
}

/**
 * The whole Copilot connection on one panel: the first-run step and the Settings dialog both show this. It reads the
 * bridge's own state, so it survives a rotation, and it never holds the token (the supervisor seals it).
 */
@Composable
fun CopilotPanel(onDone: () -> Unit, onBack: () -> Unit, doneLabel: String = FirstRunWords.NEXT) {
    val context = LocalContext.current
    val bridge by BridgeSupervisor.state.collectAsState()
    val state = bridge.copilot
    var host by remember { mutableStateOf("") }
    var showHost by remember { mutableStateOf(false) }
    var copied by remember { mutableStateOf(false) }
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }

    // A sign-in left on screen from an earlier visit is not this one.
    LaunchedEffect(Unit) { if (!state.inFlight) BridgeSupervisor.forgetCopilot() }
    // hq has to start before it can ask GitHub for a code. Waiting longer than this is a stuck start, not a slow one.
    LaunchedEffect(state is CopilotState.Starting) {
        if (state is CopilotState.Starting) {
            delay(CopilotLogic.START_WAIT_MS)
            if (BridgeSupervisor.state.value.copilot is CopilotState.Starting) {
                BridgeSupervisor.cancelCopilot()
                BridgeSupervisor.copilotFailed(CopilotWords.SLOW, CopilotWords.SLOW_NEXT)
            }
        }
    }
    LaunchedEffect(state is CopilotState.Code) {
        while (state is CopilotState.Code) {
            now = System.currentTimeMillis()
            delay(1_000L)
        }
    }
    // Off the screen: a sign-in still waiting for GitHub is dropped, and the bridge goes off again unless the owner has it on.
    DisposableEffect(Unit) {
        onDispose {
            val s = BridgeSupervisor.state.value.copilot
            if (!CopilotLogic.lockedFor(s)) {
                if (s.inFlight) BridgeSupervisor.cancelCopilot() else BridgeSupervisor.forgetCopilot()
                BridgeSupervisor.stopUnlessEnabled(context)
            }
        }
    }

    val clipboard = LocalClipboardManager.current
    when (state) {
        is CopilotState.Done -> {
            Text(CopilotWords.DONE_TITLE, style = HqType.BodyBold, color = Mts.Ink)
            Message(state.line.ifBlank { CopilotWords.DONE_LINE }, good = true)
            Text(CopilotWords.model(state.model), style = HqType.Body, color = Mts.Ink)
            Text(CopilotWords.USAGE, style = HqType.BodySm, color = Mts.InkMuted)
            GreenPill(doneLabel, onClick = onDone)
        }
        is CopilotState.Failed -> {
            Message(state.message)
            if (state.next.isNotBlank()) Text(state.next, style = HqType.Body, color = Mts.Ink)
            GreenPill(CopilotWords.TRY_AGAIN) {
                if (CopilotLogic.showsAddress(state.reason)) showHost = true
                BridgeSupervisor.forgetCopilot()
            }
            TextAction(FirstRunWords.BACK, onClick = onBack)
        }
        is CopilotState.Code -> {
            Text(CopilotWords.CODE_TITLE, style = HqType.BodyBold, color = Mts.Ink)
            Text(
                state.userCode,
                style = HqType.H2.copy(fontSize = codeSize(40), letterSpacing = 0.15.em, fontFamily = FontFamily.Monospace),
                color = Mts.Ink, textAlign = TextAlign.Center,
                modifier = Modifier.fillMaxWidth().padding(vertical = 20.dp).testTag("copilot-code"),
            )
            GreenPill(CopilotWords.OPEN_GITHUB) { openLink(context, state.verificationUri) }
            OutlinePill(if (copied) CopilotWords.COPIED else CopilotWords.COPY_CODE) {
                clipboard.setText(AnnotatedString(state.userCode))
                copied = true
            }
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                Spinner(18)
                Text(CopilotWords.WAITING, style = HqType.BodySm, color = Mts.Ink)
            }
            Text(CopilotWords.expires(CopilotLogic.countdown(state.endsAt, now)), style = HqType.Caption, color = Mts.InkMuted)
            TextAction(CopilotWords.CANCEL) { BridgeSupervisor.cancelCopilot() }
        }
        CopilotState.Starting, CopilotState.Checking, is CopilotState.Saving -> {
            val line = when (state) {
                CopilotState.Checking -> CopilotWords.CHECKING
                is CopilotState.Saving -> CopilotWords.SAVING
                else -> CopilotWords.STARTING
            }
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                Spinner(20)
                Text(line, style = HqType.Body, color = Mts.Ink)
            }
            // Leaving while the token is being sealed would leave the person unsure whether it was.
            if (!CopilotLogic.lockedFor(state)) TextAction(CopilotWords.CANCEL) { BridgeSupervisor.cancelCopilot() }
        }
        CopilotState.Idle -> {
            if (showHost) {
                PlainField(CopilotWords.HOST_LABEL, host, CopilotWords.HOST_HINT, keyboard = KeyboardType.Uri) { host = it }
                Text(CopilotWords.HOST_NOTE, style = HqType.BodySm, color = Mts.InkMuted)
            }
            GreenPill(CopilotWords.GET_CODE) {
                HqServices.ensureHubRunning(context)
                BridgeSupervisor.startCopilot(context, if (showHost) CopilotLogic.host(host) else null)
            }
            if (!showHost) OutlinePill(CopilotWords.COMPANY) { showHost = true }
            TextAction(FirstRunWords.BACK, onClick = onBack)
        }
    }
}

/** The first-run screen: a title, then the panel. */
@Composable
fun CopilotStep(onNext: () -> Unit, onBack: () -> Unit) {
    Heading(CopilotWords.TITLE, CopilotWords.BODY)
    CopilotPanel(onDone = onNext, onBack = onBack)
}

private fun openLink(context: android.content.Context, url: String) {
    runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
}
